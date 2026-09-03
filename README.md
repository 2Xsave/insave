# insave_core

Downloads Instagram reels, posts and carousels. Rust library, CLI and Python module.

[![CI](https://github.com/2Xsave/insave/actions/workflows/ci.yml/badge.svg)](https://github.com/2Xsave/insave/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

> Version `0.1.0`, not published to crates.io. The API still changes between commits.

## Features

- Videos from reels (`/reel/`) and images from posts (`/p/`)
- Multi-image carousels
- Metadata parsed from JSON blocks inside `<script>` tags
- User-Agent rotation, proxy and cookie support
- Retries with jitter and configurable timeouts
- Python bindings via pyo3/maturin

## CLI

```bash
cargo run --release -- https://www.instagram.com/reel/ABC123/
```

With options:

```bash
cargo run --release -- https://www.instagram.com/p/DEF456/ --output-root ./downloads
```

| Argument | Description |
|---|---|
| `url` | Public reel or post URL (required) |
| `--output` | File or directory name for the result |
| `--output-root` | Root directory for downloads |
| `--config` | Explicit path to the JSON config |
| `--skip-check` | Skip the pre-flight URL check |

## Rust

```rust
use insave_core::{execute_download, DownloadRequest};

let request = DownloadRequest {
    url: "https://www.instagram.com/reel/ABC123/".to_string(),
    output: None,
    skip_check: false,
    output_root: None,
    config_path: None,
    runtime_config: None,
    max_size_mb: None,
};

let outcome = execute_download(request).await?;
```

`execute_download` writes files to disk. `execute_download_binary` takes the same
request and returns the media in memory instead.

## Python

Build the module:

```bash
maturin develop            # or: cargo build --release --features python
```

```python
from insave_core import download_as_files, download_as_binary

files = download_as_files(url="https://www.instagram.com/reel/ABC123/")

binary = download_as_binary(url="https://www.instagram.com/reel/ABC123/")
for asset in binary.assets:
    print(asset.filename, len(asset.content))
```

`download_as_files` saves media files and a `metadata.json` to disk; `download_as_binary` keeps everything
in memory and writes nothing.

## Configuration

Settings are read from `instagram_config.json`. Override the path with `INSTAGRAM_CONFIG_PATH`.

```json
{
  "cookies": { "sessionid": "your_session_id" },
  "proxies": ["socks5://127.0.0.1:9050"],
  "max_retries": 3,
  "retry_backoff": 1.25,
  "request_timeout": 15.0,
  "output_dir": "downloads"
}
```

### Environment variables

| Variable | Description |
|---|---|
| `INSTAGRAM_CONFIG_PATH` | Path to the JSON config |
| `INSAVE_COOKIES_JSON` | Cookies as a JSON string |
| `INSAVE_COOKIE` | Cookies as `"a=b; c=d"` |
| `INSAVE_PROXIES` | Comma-separated proxy list |
| `INSAVE_MAX_RETRIES` | HTTP retry count |
| `INSAVE_RETRY_BACKOFF` | Base delay between retries, in seconds |
| `INSAVE_REQUEST_TIMEOUT` | Request timeout, in seconds |
| `INSAVE_ACCEPT_LANGUAGE` | Value of the `Accept-Language` header |
| `INSAVE_MAX_SIZE_MB` | Maximum download size, in megabytes |

Precedence: environment variables, then the config file, then built-in defaults.

## License

MIT — see [LICENSE](LICENSE).
