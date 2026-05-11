<div align="center">

# 📸 insave_core
**Rust-библиотека и CLI для скачивания рилсов и постов Instagram (видео, фото, карусели)**

[![CI](https://github.com/2Xsave/insave/actions/workflows/ci.yml/badge.svg?style=for-the-badge)](https://github.com/2Xsave/insave/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-green?style=for-the-badge)](LICENSE)
[![Crate](https://img.shields.io/badge/Crate-insave__core-orange?style=for-the-badge&logo=rust)](https://github.com/2Xsave/insave)

</div>

## ✨ Возможности

- Скачивание видео из рилсов (`/reel/`) и изображений из постов (`/p/`)
- Поддержка каруселей (несколько фото в одном посте)
- Парсинг метаданных через JSON-блоки в `<script>` тегах
- Ротация User-Agent, поддержка прокси и cookies
- Повторные попытки с джиттером и управление таймаутами
- Python-биндинги через pyo3/maturin

## 🚀 Быстрый старт (CLI)

```bash
cargo run --release -- https://www.instagram.com/reel/ABC123/
cargo run --release -- https://www.instagram.com/p/DEF456/ --output-root ./downloads
```

### Аргументы

| Аргумент | Описание |
|---|---|
| `url` | Публичная ссылка на рилс или пост (обязателен) |
| `--output` | Желаемое имя файла или каталога |
| `--output-root` | Корень файлов выгрузки |
| `--config` | Явный путь к JSON-конфигу |
| `--skip-check` | Пропустить предварительную проверку |

## 🦀 Rust API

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

## 🐍 Python API

Сборка Python-модуля:

```bash
cargo build --release --features python
# либо используйте maturin для упаковки в wheel
maturin develop
```

Использование:

```python
from insave_core import download_as_files, download_as_binary

files = download_as_files(url="https://www.instagram.com/reel/ABC123/")

binary = download_as_binary(url="https://www.instagram.com/p/DEF456/")
for asset in binary.assets:
    print(asset.filename, len(asset.content))
```

`download_as_binary` не создаёт файлы на диске — все данные живут в памяти. `download_as_files` сохраняет медиа и `metadata.json` рядом с ассетами.

## ⚙️ Конфигурация

Настройки берутся из `instagram_config.json` (путь можно переопределить через `INSTAGRAM_CONFIG_PATH`).

Пример конфига:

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

### Переменные окружения

| Переменная | Описание |
|---|---|
| `INSTAGRAM_CONFIG_PATH` | Путь к JSON-конфигу |
| `INSAVE_COOKIES_JSON` | JSON-строка с парами cookie |
| `INSAVE_COOKIE` | Простая строка `"a=b; c=d"` |
| `INSAVE_PROXIES` | Список прокси через запятую |
| `INSAVE_MAX_RETRIES` | Количество попыток повтора HTTP |
| `INSAVE_RETRY_BACKOFF` | Базовая задержка между повторами (секунды) |
| `INSAVE_REQUEST_TIMEOUT` | Таймаут запроса (секунды) |
| `INSAVE_ACCEPT_LANGUAGE` | Значение заголовка `Accept-Language` |

Приоритет: переменные окружения → значения из файла → значения по умолчанию.

## 📄 Лицензия

MIT — см. [LICENSE](LICENSE).
