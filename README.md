# insave_core

`insave_core` — асинхронная библиотека и CLI‑утилита на Rust для скачивания контента из Instagram (рилсы, посты) и сохранения структурированных метаданных. Крейт можно использовать напрямую из Rust/CLI или собирать как Python‑модуль через `pyo3`.

## Возможности

- Загрузка видео из рилсов Instagram по публичной ссылке
- Загрузка изображений из постов Instagram (включая карусели)
- Автоматическое извлечение метаданных через HTML (JSON блоки в `<script>` тегах)
- Поддержка MP4 видео и JPEG/PNG изображений
- Гибкое управление User‑Agent, прокси и cookies через файл конфигурации и переменные окружения
- Повторные попытки с джиттером, управление таймаутами
- Автоматическое сохранение JSON‑описания выгрузки в каталоге ассетов
- Поддержка Python биндингов через `pyo3`

## Архитектура

| Модуль | Назначение |
| --- | --- |
| `cli` | Определение аргументов командной строки (URL, пути вывода, флаги пропуска проверки). |
| `main` | Точка входа CLI, формирование `DownloadRequest` и вывод итогов. |
| `lib` | Общедоступное API (`execute_download`, структуры `DownloadRequest`/`DownloadOutcome`, Python биндинг). |
| `client` | HTTP‑клиент Instagram: управление идентичностями, cookies, прокси, скачивание медиа, сохранение метаданных. |
| `metadata` | Извлечение метаданных из HTML (поиск JSON блоков, извлечение `video_versions`, `image_versions2`, нормализация URL). |
| `config` | Загрузка конфигурации из файла и переменных окружения. |
| `constants` | Константы (User-Agent строки, базовые URL). |

## Использование

### CLI

```bash
# Скачать рилс
cargo run --release -- https://www.instagram.com/reel/DLcgOuZqx4_/

# Скачать пост
cargo run --release -- https://www.instagram.com/p/ABC123/

# Указать путь сохранения
cargo run --release -- https://www.instagram.com/reel/DLcgOuZqx4_/ --output ./downloads/video.mp4

# Использовать конфигурационный файл
cargo run --release -- https://www.instagram.com/reel/DLcgOuZqx4_/ --config instagram_config.json
```

### Rust API

```rust
use insave_core::{execute_download, DownloadRequest};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let request = DownloadRequest {
        url: "https://www.instagram.com/reel/DLcgOuZqx4_/".to_string(),
        output: None,
        skip_check: false,
        output_root: Some(PathBuf::from("./downloads")),
        config_path: None,
        runtime_config: None,
    };

    let outcome = execute_download(request).await?;
    println!("Скачано: {:?}", outcome.assets);
    Ok(())
}
```

### Python API

```python
import insave_core

# Скачать в файлы
outcome = insave_core.download_as_files(
    url="https://www.instagram.com/reel/DLcgOuZqx4_/",
    output_root="./downloads"
)
print(f"Скачано: {outcome.assets}")

# Скачать в память (binary)
outcome = insave_core.download_as_binary(
    url="https://www.instagram.com/reel/DLcgOuZqx4_/"
)
for asset in outcome.assets:
    print(f"Файл: {asset.filename}, размер: {len(asset.content)}")
```

## Конфигурация

Создайте файл `instagram_config.json`:

```json
{
  "cookies": {
    "sessionid": "your_session_id"
  },
  "desktop_user_agents": [
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36..."
  ],
  "mobile_user_agents": [
    "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36..."
  ],
  "proxies": [],
  "max_retries": 3,
  "retry_backoff": 1.25,
  "request_timeout": 15.0,
  "output_dir": "downloads",
  "accept_language": "ru-RU,ru;q=0.9",
  "metadata_filename": "metadata.json"
}
```

Или используйте переменные окружения:

- `INSTAGRAM_CONFIG_PATH` — путь к конфигурационному файлу
- `INSAVE_COOKIES_JSON` — JSON строка с cookies
- `INSAVE_COOKIE` — строка cookies в формате `key=value;key2=value2`
- `INSAVE_PROXIES` — список прокси через запятую
- `INSAVE_MAX_RETRIES` — максимальное количество повторов
- `INSAVE_RETRY_BACKOFF` — задержка между повторами (секунды)
- `INSAVE_REQUEST_TIMEOUT` — таймаут запроса (секунды)
- `INSAVE_ACCEPT_LANGUAGE` — язык для заголовка Accept-Language

## Сборка

```bash
# Обычная сборка
cargo build --release

# С Python биндингами
cargo build --release --features python
```

## Особенности реализации

- **Извлечение видео**: Парсер ищет `video_versions` в JSON блоках HTML (структура `xdt_api__v1__media__shortcode__web_info.items[0]`), выбирает версию с лучшим качеством (максимальный `type`)
- **Извлечение изображений**: Парсер ищет `image_versions2.candidates` для одиночных постов и `carousel_media` для каруселей, выбирает лучшее качество
- **Нормализация URL**: Декодирует экранированные символы (`\/`, `\u0026`, `\u00253D`) и URL-кодирование
- **Рекурсивный поиск**: Глубокий поиск `video_versions` и `image_versions2` на любом уровне вложенности JSON
- **Удаление дубликатов**: Оставляет версию видео с максимальным приоритетом (качеством)

## Поддерживаемые типы контента

- **Рилсы** (`/reel/`) — видео контент
- **Посты** (`/p/`) — одиночные изображения или карусели изображений

## Лицензия

См. основной проект TTSave.
