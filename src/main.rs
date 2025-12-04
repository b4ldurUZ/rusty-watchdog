use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value; // <--- neu
use tokio::fs::File;
use tokio::io::{AsyncBufReadExt, BufReader, SeekFrom};
use tokio::io::AsyncSeekExt;

#[derive(Parser)]
struct Args {
	/// Pfad zur Logdatei. Wenn nicht angegeben, wird stdin verwendet (- für stdin).
	#[arg(long, default_value = "-")]
	log: String,

	/// Pfad zum Contract JSON
	#[arg(long, default_value = "contracts/service_contract.json")]
	contract: PathBuf,
}

#[derive(Deserialize)]
struct Contract {
	endpoints: Vec<Endpoint>,
}

#[derive(Deserialize)]
struct Endpoint {
	method: String,
	path_regex: String,
	allowed_statuses: Vec<u16>,
	#[serde(skip)]
	compiled: Option<Regex>,
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();

	let contract: Contract = {
		let data = tokio::fs::read(&args.contract)
			.await
			.with_context(|| format!("failed to read contract file {:?}", args.contract))?;
		let mut c: Contract = serde_json::from_slice(&data).context("invalid contract JSON")?;
		for ep in &mut c.endpoints {
			ep.compiled = Some(Regex::new(&ep.path_regex).with_context(|| {
				format!("invalid path_regex '{}' in contract", ep.path_regex)
			})?);
		}
		c
	};

	if args.log == "-" {
		// read from stdin
		let stdin = tokio::io::stdin();
		let reader = BufReader::new(stdin);
		tail_reader(reader, &contract).await?;
	} else {
		// open file and seek to end, then tail
		let path = PathBuf::from(&args.log);
		let file = File::open(&path)
			.await
			.with_context(|| format!("failed to open log file {:?}", path))?;
		let mut file = file;
		// start at EOF (tail -f behavior)
		let _ = file.seek(SeekFrom::End(0)).await;
		let reader = BufReader::new(file);
		tail_reader(reader, &contract).await?;
	}

	Ok(())
}

async fn tail_reader<R: tokio::io::AsyncRead + Unpin>(mut reader: BufReader<R>, contract: &Contract) -> Result<()> {
	let mut line = String::new();
	loop {
		line.clear();
		let n = reader.read_line(&mut line).await?;
		if n == 0 {
			tokio::time::sleep(Duration::from_millis(200)).await;
			continue;
		}

		// Versuche JSON zu parsen
		let parsed: Value = match serde_json::from_str(&line) {
			Ok(v) => v,
			Err(_) => {
				// nicht-JSON-Zeile ignorieren
				continue;
			}
		};

		// Helper closures zum extrahieren
		let get_str = |v: &Value, keys: &[&str]| -> Option<String> {
			for &k in keys {
				if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
					return Some(s.to_string());
				}
			}
			None
		};

		// Versuche Methode aus mehreren möglichen Orten zu lesen
		let method = get_str(&parsed, &["request_method", "method", "httpMethod", "requestMethod"])
			.or_else(|| {
				// request.headers[":method"]
				parsed.get("request")
					.and_then(|r| r.get("headers"))
					.and_then(|h| h.get(":method"))
					.and_then(|m| m.as_str().map(|s| s.to_string()))
			});

		// Versuche Pfad/URL zu lesen
		let path = get_str(&parsed, &["path", "request_path", "url", "request_url"])
			.or_else(|| {
				parsed.get("request")
					.and_then(|r| r.get("headers"))
					.and_then(|h| h.get(":path"))
					.and_then(|p| p.as_str().map(|s| s.to_string()))
			});

		// Versuche Statuscode zu lesen
		let status = parsed.get("response_code")
			.and_then(|v| v.as_u64())
			.or_else(|| parsed.get("status").and_then(|v| v.as_u64()))
			.or_else(|| parsed.get("response").and_then(|r| r.get("code")).and_then(|c| c.as_u64()));

		if let (Some(method), Some(path), Some(status_u64)) = (method, path, status) {
			let status = status_u64 as u16;
			if !is_allowed(&method, &path, status, contract) {
				println!(
					r#"VIOLATION: method={} path={} status={} line={}"#,
					method,
					path,
					status,
					line.trim_end()
				);
			}
		} else {
			// optional: fehlende Felder ignorieren
			continue;
		}
	}
}

fn is_allowed(method: &str, path: &str, status: u16, contract: &Contract) -> bool {
	for ep in &contract.endpoints {
		if ep.method.eq_ignore_ascii_case(method) {
			if let Some(re) = &ep.compiled {
				if re.is_match(path) {
					return ep.allowed_statuses.iter().any(|&s| s == status);
				}
			}
		}
	}
	// If no matching endpoint found in contract, consider this a violation:
	false
}
