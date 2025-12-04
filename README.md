Kompilieren & starten:

1) cargo build
2) cargo run -- --log /path/to/istio-proxy.log --contract ./contracts/service_contract.json

Hinweis: Wenn --log "-" wird stdin gelesen (nützlich beim Testen mit tail -f).
