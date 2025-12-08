# Envoy Log Contract Validator

A Rust-based service that monitors Envoy proxy logs in real-time and validates HTTP traffic against OpenAPI 3.0 contracts to detect contract violations.

## Overview

This service reads Envoy/Istio proxy logs (typically in JSON format) from stdin or a file, extracts HTTP request/response information, and validates that the observed status codes match what's defined in your OpenAPI specifications. It's particularly useful for:

- **Runtime contract testing** - Catch unexpected API responses in production or staging environments
- **Contract drift detection** - Identify when services return status codes not documented in the OpenAPI spec
- **Integration monitoring** - Ensure microservices adhere to their published contracts

## How It Works

1. **Log Ingestion**: Reads JSON-formatted logs line-by-line from stdin (default) or a specified file
2. **Request Extraction**: Parses each log entry to extract HTTP method, path, and response status code
3. **OpenAPI Parsing**: Loads and parses OpenAPI 3.0 specifications (YAML or JSON format)
4. **Path Matching**: Converts OpenAPI path patterns (e.g., `/api/v1/items/{id}`) to regex for matching actual requests
5. **Validation**: Checks if the observed status code is listed in the OpenAPI spec for that endpoint
6. **Violation Reporting**: Prints violations to stdout with full details for alerting/logging

## Installation

### Prerequisites

- Rust 1.70+ (install via [rustup](https://rustup.rs/))

### Build

```bash
cd rusty-watchdog
cargo build --release
```

The compiled binary will be at `target/release/istio-log-agent`

## Usage

### Basic Usage (stdin)

Read logs from stdin - perfect for piping Envoy logs:

```bash
# Pipe logs directly
envoy-logs-command | cargo run -- --contract ./contracts/openapi.yaml

# Or from a log stream
tail -f /var/log/envoy/access.log | cargo run -- --contract ./contracts/openapi.yaml
```

### File Monitoring

Monitor an existing log file (tail -f behavior):

```bash
cargo run -- --log /path/to/envoy.log --contract ./contracts/openapi.yaml
```

### Command Line Options

- `--log <PATH>` - Path to log file, or `-` for stdin (default: `-`)
- `--contract <PATH>` - Path to OpenAPI contract file (default: `contracts/openapi.yaml`)

## OpenAPI Contract Format

The service accepts standard OpenAPI 3.0 specifications in YAML or JSON format. Only the status codes defined in the `responses` section are considered valid.

### Example Contract

```yaml
openapi: 3.0.0
info:
  title: Items API
  version: 1.0.0
paths:
  /api/v1/items/{id}:
    get:
      summary: Get item by ID
      parameters:
        - name: id
          in: path
          required: true
          schema:
            type: integer
      responses:
        '200':
          description: Success
        '404':
          description: Not found
  /api/v1/items:
    post:
      summary: Create item
      responses:
        '201':
          description: Created
        '400':
          description: Bad request
```

In this example:
- `GET /api/v1/items/123` returning `200` or `404` is valid
- `GET /api/v1/items/123` returning `500` is a **violation**
- `POST /api/v1/items` returning `201` or `400` is valid
- `POST /api/v1/items` returning `200` is a **violation**

## Log Format

The service expects JSON-formatted logs with HTTP request/response information. It supports various field naming conventions commonly used by Envoy/Istio:

### Supported Field Names

- **Method**: `request_method`, `method`, `httpMethod`, `requestMethod`, or `request.headers[":method"]`
- **Path**: `path`, `request_path`, `url`, `request_url`, or `request.headers[":path"]`
- **Status**: `response_code`, `status`, or `response.code`

### Example Log Entry

```json
{
  "request_method": "GET",
  "path": "/api/v1/items/123",
  "response_code": 404,
  "timestamp": "2025-12-08T12:00:00Z"
}
```

## Output

When a violation is detected, the service prints to stdout:

```
VIOLATION: method=GET path=/api/v1/items/123 status=500 line={"request_method":"GET","path":"/api/v1/items/123","response_code":500}
```

This output can be:
- Redirected to a file for analysis
- Piped to alerting tools
- Ingested by log aggregation systems (Elasticsearch, Splunk, etc.)

## Architecture

### Components

1. **Log Reader** (`tail_reader`) - Async line-by-line reader with support for stdin and file tailing
2. **OpenAPI Parser** (`load_openapi_contract`) - Parses OpenAPI specs and builds internal contract representation
3. **Path Converter** (`convert_openapi_path_to_regex`) - Converts OpenAPI path patterns to regex
4. **Validator** (`is_allowed`) - Checks if method/path/status combinations are valid
5. **Log Parser** - Extracts HTTP details from various JSON log formats

### Performance Characteristics

- **Async I/O**: Uses Tokio for non-blocking log reading
- **Minimal Memory**: Streams logs line-by-line without buffering
- **Fast Matching**: Pre-compiles regex patterns during startup
- **Low Latency**: ~1ms validation per log entry on modern hardware

## Use Cases

### Production Monitoring

```bash
kubectl logs -f pod/my-service -c istio-proxy | istio-log-agent --contract contracts/my-service.yaml
```

### CI/CD Integration Tests

```bash
# Run integration tests and validate all traffic
run-integration-tests.sh | tee test-logs.json | istio-log-agent --contract contracts/api.yaml
if [ $? -ne 0 ]; then
  echo "Contract violations detected!"
  exit 1
fi
```

### Sidecar Deployment

Deploy as a sidecar container that monitors the istio-proxy logs and exports violations to your observability platform.

## Limitations

- Only validates status codes, not request/response schemas
- Path parameters are treated as regex wildcards (any non-slash characters)
- OpenAPI `$ref` references to external path items are currently skipped
- Status code ranges (2XX, 4XX) in OpenAPI specs are ignored

## Contributing

Contributions welcome! The codebase is structured for easy extension:
- Add new log format parsers in `tail_reader`
- Extend OpenAPI feature support in `load_openapi_contract`
- Add response body validation capabilities

## License

See LICENSE file for details.

