Kompilieren & starten:

1) cargo build
2) cargo run -- --log - --contract ./contracts/openapi.yaml

Hinweis: 
- Der Service liest standardmäßig von stdin (--log -), perfekt für: `envoy-logs | cargo run`
- Unterstützt OpenAPI 3.0 Contracts (YAML oder JSON)
- Validiert HTTP-Methode, Pfad und Status-Codes gegen die OpenAPI-Spezifikation

