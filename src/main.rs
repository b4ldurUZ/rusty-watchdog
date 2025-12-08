use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use openapiv3::OpenAPI;
use regex::Regex;
use serde_json::Value;
use tokio::fs::File;
use tokio::io::{AsyncBufReadExt, BufReader, SeekFrom};
use tokio::io::AsyncSeekExt;

#[derive(Parser)]
struct Args {
    /// Path to log file, or "-" for stdin
    #[arg(long, default_value = "-")]
    log: String,

    /// Path to OpenAPI contract file (JSON or YAML)
    #[arg(long, default_value = "contracts/openapi.yaml")]
    contract: PathBuf,
}

struct Contract {
    endpoints: Vec<Endpoint>,
}

struct Endpoint {
    method: String,
    path_regex: String,
    allowed_statuses: Vec<u16>,
    compiled: Regex,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let contract = load_openapi_contract(&args.contract).await?;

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

async fn load_openapi_contract(path: &PathBuf) -> Result<Contract> {
    let data = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read contract file {:?}", path))?;

    // Try to parse as YAML first, then JSON
    let openapi: OpenAPI = if path.extension().and_then(|s| s.to_str()) == Some("json") {
        serde_json::from_str(&data).context("invalid OpenAPI JSON")?
    } else {
        serde_yaml::from_str(&data).context("invalid OpenAPI YAML")?
    };

    let mut endpoints = Vec::new();

    // Extract endpoints from OpenAPI paths
    for (path_pattern, path_item_ref) in openapi.paths.iter() {
        // Dereference ReferenceOr to get PathItem
        let path_item = match path_item_ref {
            openapiv3::ReferenceOr::Item(item) => item,
            openapiv3::ReferenceOr::Reference { .. } => continue, // Skip references for now
        };

        let operations = vec![
            ("GET", &path_item.get),
            ("POST", &path_item.post),
            ("PUT", &path_item.put),
            ("DELETE", &path_item.delete),
            ("PATCH", &path_item.patch),
            ("HEAD", &path_item.head),
            ("OPTIONS", &path_item.options),
            ("TRACE", &path_item.trace),
        ];

        for (method, operation_ref) in operations {
            if let Some(operation) = operation_ref {
                // Convert OpenAPI path pattern to regex
                // OpenAPI uses {param} for path parameters, convert to regex
                let regex_pattern = convert_openapi_path_to_regex(path_pattern);
                let compiled = Regex::new(&regex_pattern)
                    .with_context(|| format!("invalid path pattern '{}' converted to regex '{}'", path_pattern, regex_pattern))?;

                // Extract allowed status codes from responses
                let mut allowed_statuses = Vec::new();
                for (status_code, _) in &operation.responses.responses {
                    if let Some(code) = parse_status_code(status_code) {
                        allowed_statuses.push(code);
                    }
                }

                // If no explicit status codes, allow common success codes
                if allowed_statuses.is_empty() {
                    allowed_statuses = vec![200, 201, 204];
                }

                endpoints.push(Endpoint {
                    method: method.to_string(),
                    path_regex: regex_pattern.clone(),
                    allowed_statuses,
                    compiled,
                });
            }
        }
    }

    Ok(Contract { endpoints })
}

fn convert_openapi_path_to_regex(openapi_path: &str) -> String {
    // Convert OpenAPI path like /api/v1/items/{id} to regex ^/api/v1/items/[^/]+$
    let mut regex = String::from("^");
    let mut chars = openapi_path.chars().peekable();
    
    while let Some(ch) = chars.next() {
        if ch == '{' {
            // Skip until closing brace
            while let Some(c) = chars.next() {
                if c == '}' {
                    break;
                }
            }
            // Replace parameter with regex pattern
            regex.push_str("[^/]+");
        } else {
            // Escape regex special characters
            match ch {
                '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '|' | '\\' => {
                    regex.push('\\');
                    regex.push(ch);
                }
                _ => regex.push(ch),
            }
        }
    }
    
    regex.push('$');
    regex
}

fn parse_status_code(status: &openapiv3::StatusCode) -> Option<u16> {
    match status {
        openapiv3::StatusCode::Code(code) => Some(*code),
        openapiv3::StatusCode::Range(_) => None, // Ignore ranges like 2XX, 4XX
    }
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

        // Try to parse as JSON
        let parsed: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                // Ignore non-JSON lines
                continue;
            }
        };

        // Helper closure for extracting strings
        let get_str = |v: &Value, keys: &[&str]| -> Option<String> {
            for &k in keys {
                if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
                    return Some(s.to_string());
                }
            }
            None
        };

        // Try to read method from multiple possible locations
        let method = get_str(&parsed, &["request_method", "method", "httpMethod", "requestMethod"])
            .or_else(|| {
                // request.headers[":method"]
                parsed.get("request")
                    .and_then(|r| r.get("headers"))
                    .and_then(|h| h.get(":method"))
                    .and_then(|m| m.as_str().map(|s| s.to_string()))
            });

        // Try to read path/URL
        let path = get_str(&parsed, &["path", "request_path", "url", "request_url"])
            .or_else(|| {
                parsed.get("request")
                    .and_then(|r| r.get("headers"))
                    .and_then(|h| h.get(":path"))
                    .and_then(|p| p.as_str().map(|s| s.to_string()))
            });

        // Try to read status code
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
            // Optional: ignore missing fields
            continue;
        }
    }
}

fn is_allowed(method: &str, path: &str, status: u16, contract: &Contract) -> bool {
    for ep in &contract.endpoints {
        if ep.method.eq_ignore_ascii_case(method) {
            if ep.compiled.is_match(path) {
                return ep.allowed_statuses.iter().any(|&s| s == status);
            }
        }
    }
    // If no matching endpoint found in contract, consider this a violation:
    false
}
