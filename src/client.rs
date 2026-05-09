use crate::{
    config::RuntimeConfig,
    constants::{DEFAULT_DESKTOP, DEFAULT_MOBILE, INSTAGRAM_BASE_URL},
    metadata::{metadata_document, path_to_string, PostMetadata},
};
use anyhow::{anyhow, Context, Result};
use rand::{seq::SliceRandom, Rng};
use reqwest::header::CONTENT_LENGTH;
use reqwest::{
    header::{self, HeaderMap, HeaderName, HeaderValue},
    Client, Method, Proxy,
};
use reqwest_cookie_store::{CookieStore, CookieStoreMutex, RawCookie};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{fs as tokio_fs, io::AsyncWriteExt};
use url::Url;

const NAV_HEADERS: &[(&str, &str)] = &[
    (
        "accept",
        "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
    ),
    ("priority", "u=0, i"),
    ("sec-fetch-dest", "document"),
    ("sec-fetch-mode", "navigate"),
    ("sec-fetch-site", "none"),
    ("sec-fetch-user", "?1"),
    ("upgrade-insecure-requests", "1"),
];

const VIDEO_HEADERS: &[(&str, &str)] = &[
    ("accept", "*/*"),
    ("origin", "https://www.instagram.com"),
    ("priority", "u=1, i"),
    ("referer", "https://www.instagram.com/"),
    ("sec-fetch-dest", "empty"),
    ("sec-fetch-mode", "cors"),
    ("sec-fetch-site", "cross-site"),
];

const IMAGE_HEADERS: &[(&str, &str)] = &[
    (
        "accept",
        "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
    ),
    ("accept-language", "ru-RU,ru;q=0.9"),
    ("cache-control", "no-cache"),
    ("pragma", "no-cache"),
    ("priority", "i"),
    ("referer", "https://www.instagram.com/"),
    ("sec-fetch-dest", "image"),
    ("sec-fetch-mode", "no-cors"),
    ("sec-fetch-site", "cross-site"),
    ("sec-fetch-storage-access", "none"),
];

struct IdentityTemplate {
    sec_ch_ua: &'static str,
    sec_ch_ua_mobile: &'static str,
    sec_ch_ua_platform: &'static str,
}

const DESKTOP_IDENTITY: IdentityTemplate = IdentityTemplate {
    sec_ch_ua: r#""Google Chrome";v="135", "Not-A.Brand";v="8", "Chromium";v="135""#,
    sec_ch_ua_mobile: "?0",
    sec_ch_ua_platform: "\"Linux\"",
};

const MOBILE_IDENTITY: IdentityTemplate = IdentityTemplate {
    sec_ch_ua: r#""Not?A_Brand";v="8", "Chromium";v="120", "Google Chrome";v="120""#,
    sec_ch_ua_mobile: "?1",
    sec_ch_ua_platform: "\"Android\"",
};

#[derive(Clone)]
struct Identity {
    user_agent: String,
    sec_ch_ua: String,
    sec_ch_ua_mobile: String,
    sec_ch_ua_platform: String,
    proxy: Option<String>,
}

pub struct InstagramClient {
    config: RuntimeConfig,
    cookie_store: Arc<CookieStoreMutex>,
    client: Client,
    identity: Identity,
    output_root: PathBuf,
    metadata_filename: String,
}

impl InstagramClient {
    pub fn new(config: RuntimeConfig, ensure_output_dir: bool) -> Result<Self> {
        let cookie_store = Arc::new(CookieStoreMutex::new(CookieStore::default()));
        let identity = Identity {
            user_agent: config
                .desktop_user_agents
                .first()
                .cloned()
                .unwrap_or_else(|| DEFAULT_DESKTOP[0].to_string()),
            sec_ch_ua: DESKTOP_IDENTITY.sec_ch_ua.into(),
            sec_ch_ua_mobile: DESKTOP_IDENTITY.sec_ch_ua_mobile.into(),
            sec_ch_ua_platform: DESKTOP_IDENTITY.sec_ch_ua_platform.into(),
            proxy: config.proxies.first().cloned(),
        };

        let client = Self::build_http_client(&config, &identity, cookie_store.clone())?;
        let output_root = config.output_dir.clone();
        if ensure_output_dir {
            std::fs::create_dir_all(&output_root).ok();
        }

        if !config.cookies.is_empty() {
            let origin = Url::parse(INSTAGRAM_BASE_URL)?;
            let mut store = cookie_store.lock().unwrap();
            for (name, value) in &config.cookies {
                let raw = RawCookie::new(name.clone(), value.clone());
                let _ = store.insert_raw(&raw, &origin);
            }
        }

        Ok(Self {
            metadata_filename: config.metadata_filename.clone(),
            config,
            cookie_store,
            client,
            identity,
            output_root,
        })
    }

    pub fn output_root(&self) -> &Path {
        &self.output_root
    }

    pub fn max_size_mb(&self) -> Option<u64> {
        self.config.max_size_mb
    }

    fn build_http_client(
        config: &RuntimeConfig,
        identity: &Identity,
        cookie_store: Arc<CookieStoreMutex>,
    ) -> Result<Client> {
        let mut builder = Client::builder()
            .cookie_provider(cookie_store)
            .redirect(reqwest::redirect::Policy::limited(10))
            .timeout(Duration::from_secs_f32(config.request_timeout));

        if let Some(proxy_url) = &identity.proxy {
            builder = builder.proxy(Proxy::all(proxy_url).context("Invalid proxy URL")?);
        }

        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            header::USER_AGENT,
            HeaderValue::from_str(&identity.user_agent)?,
        );
        builder = builder.default_headers(default_headers);
        Ok(builder.build()?)
    }

    fn rotate_identity(&mut self, use_mobile: bool) -> Result<()> {
        let pool = if use_mobile {
            &self.config.mobile_user_agents
        } else {
            &self.config.desktop_user_agents
        };
        let fallback_pool = if use_mobile {
            DEFAULT_MOBILE
        } else {
            DEFAULT_DESKTOP
        };
        let mut rng = rand::thread_rng();
        let user_agent = pool
            .choose(&mut rng)
            .cloned()
            .or_else(|| fallback_pool.choose(&mut rng).map(|s| s.to_string()))
            .unwrap_or_else(|| fallback_pool[0].to_string());
        let template = if use_mobile {
            &MOBILE_IDENTITY
        } else {
            &DESKTOP_IDENTITY
        };
        let proxy = if self.config.proxies.is_empty() {
            None
        } else {
            self.config.proxies.choose(&mut rng).cloned()
        };
        self.identity = Identity {
            user_agent,
            sec_ch_ua: template.sec_ch_ua.into(),
            sec_ch_ua_mobile: template.sec_ch_ua_mobile.into(),
            sec_ch_ua_platform: template.sec_ch_ua_platform.into(),
            proxy,
        };
        self.client =
            Self::build_http_client(&self.config, &self.identity, self.cookie_store.clone())?;
        Ok(())
    }

    fn build_headers(&self, template: &[(&str, &str)]) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        for (key, value) in template {
            insert_header(&mut headers, key, value)?;
        }
        insert_header(&mut headers, "user-agent", &self.identity.user_agent)?;
        insert_header(&mut headers, "sec-ch-ua", &self.identity.sec_ch_ua)?;
        insert_header(
            &mut headers,
            "sec-ch-ua-mobile",
            &self.identity.sec_ch_ua_mobile,
        )?;
        insert_header(
            &mut headers,
            "sec-ch-ua-platform",
            &self.identity.sec_ch_ua_platform,
        )?;
        insert_header(
            &mut headers,
            "accept-language",
            &self.config.accept_language,
        )?;
        Ok(headers)
    }

    async fn send_request(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<serde_json::Value>,
    ) -> Result<reqwest::Response> {
        let mut retries = self.config.max_retries.max(1);
        let mut last_error = None;
        while retries > 0 {
            let mut builder = self
                .client
                .request(method.clone(), url)
                .headers(headers.clone());
            if let Some(payload) = &body {
                builder = builder.json(payload);
            }
            match builder.send().await {
                Ok(response) => {
                    if response.status().is_success() {
                        return Ok(response);
                    } else {
                        last_error =
                            Some(anyhow!("HTTP {} for {}", response.status(), response.url()));
                    }
                }
                Err(err) => last_error = Some(err.into()),
            }
            retries -= 1;
            if retries > 0 {
                let jitter: f32 = rand::thread_rng().gen_range(0.0..0.5);
                tokio::time::sleep(Duration::from_secs_f32(self.config.retry_backoff + jitter))
                    .await;
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("Unknown request error")))
    }

    pub async fn fetch_initial_page(&mut self, url: &str, use_mobile: bool) -> Result<String> {
        self.rotate_identity(use_mobile)?;
        let headers = self.build_headers(NAV_HEADERS)?;
        let response = self
            .send_request(Method::GET, url, headers, None)
            .await
            .context("fetch initial page failed")?;
        Ok(response.text().await?)
    }

    pub async fn download_video(
        &self,
        url: &str,
        destination: &Path,
        max_size_mb: Option<u64>,
    ) -> Result<PathBuf> {
        if let Some(parent) = destination.parent() {
            tokio_fs::create_dir_all(parent).await?;
        }
        let headers = self.build_headers(VIDEO_HEADERS)?;
        let mut response = self.send_request(Method::GET, url, headers, None).await?;

        if let Some(max_mb) = max_size_mb {
            if let Some(content_length) = response.headers().get(CONTENT_LENGTH) {
                if let Ok(size_str) = content_length.to_str() {
                    if let Ok(size_bytes) = size_str.parse::<u64>() {
                        let size_mb = size_bytes / (1024 * 1024);
                        if size_mb > max_mb {
                            return Err(anyhow!(
                                "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                                size_bytes as f64 / (1024.0 * 1024.0),
                                max_mb
                            ));
                        }
                    }
                }
            }
        }

        let mut file = tokio_fs::File::create(destination).await?;
        let mut total_size: u64 = 0;
        while let Some(chunk) = response.chunk().await? {
            total_size += chunk.len() as u64;
            if let Some(max_mb) = max_size_mb {
                let size_mb = total_size / (1024 * 1024);
                if size_mb > max_mb {
                    return Err(anyhow!(
                        "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                        total_size as f64 / (1024.0 * 1024.0),
                        max_mb
                    ));
                }
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(destination.to_path_buf())
    }

    pub async fn download_images(
        &self,
        urls: &[String],
        destination: &Path,
        max_size_mb: Option<u64>,
    ) -> Result<Vec<PathBuf>> {
        tokio_fs::create_dir_all(destination).await?;
        // NOTE: строим заголовки вручную, чтобы не перезаписывать accept-language из IMAGE_HEADERS
        let mut headers = HeaderMap::new();
        for (key, value) in IMAGE_HEADERS {
            insert_header(&mut headers, key, value)?;
        }
        insert_header(&mut headers, "user-agent", &self.identity.user_agent)?;
        insert_header(&mut headers, "sec-ch-ua", &self.identity.sec_ch_ua)?;
        insert_header(
            &mut headers,
            "sec-ch-ua-mobile",
            &self.identity.sec_ch_ua_mobile,
        )?;
        insert_header(
            &mut headers,
            "sec-ch-ua-platform",
            &self.identity.sec_ch_ua_platform,
        )?;
        let mut paths = Vec::new();
        for (idx, url) in urls.iter().enumerate() {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                continue;
            }

            let extension = if url.starts_with("http://") || url.starts_with("https://") {
                if let Ok(parsed_url) = Url::parse(url) {
                    Path::new(parsed_url.path())
                        .extension()
                        .map(|ext| ext.to_string_lossy().to_string())
                        .unwrap_or_else(|| "jpg".into())
                } else {
                    url.split('?')
                        .next()
                        .and_then(|path| Path::new(path).extension())
                        .map(|ext| ext.to_string_lossy().to_string())
                        .unwrap_or_else(|| "jpg".into())
                }
            } else {
                url.split('?')
                    .next()
                    .and_then(|path| Path::new(path).extension())
                    .map(|ext| ext.to_string_lossy().to_string())
                    .unwrap_or_else(|| "jpg".into())
            };
            let cleaned = extension.trim_start_matches('.');
            let ext = if cleaned.is_empty() { "jpg" } else { cleaned };
            let file_path = destination.join(format!("{:02}.{}", idx + 1, ext));

            let mut response = self
                .send_request(Method::GET, url, headers.clone(), None)
                .await?;

            if let Some(max_mb) = max_size_mb {
                if let Some(content_length) = response.headers().get(CONTENT_LENGTH) {
                    if let Ok(size_str) = content_length.to_str() {
                        if let Ok(size_bytes) = size_str.parse::<u64>() {
                            let size_mb = size_bytes / (1024 * 1024);
                            if size_mb > max_mb {
                                return Err(anyhow!(
                                    "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                                    size_bytes as f64 / (1024.0 * 1024.0),
                                    max_mb
                                ));
                            }
                        }
                    }
                }
            }

            let mut file = tokio_fs::File::create(&file_path).await?;
            let mut total_size: u64 = 0;
            while let Some(chunk) = response.chunk().await? {
                total_size += chunk.len() as u64;
                if let Some(max_mb) = max_size_mb {
                    let size_mb = total_size / (1024 * 1024);
                    if size_mb > max_mb {
                        return Err(anyhow!(
                            "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                            total_size as f64 / (1024.0 * 1024.0),
                            max_mb
                        ));
                    }
                }
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            paths.push(file_path);
        }
        Ok(paths)
    }

    pub async fn persist_metadata(
        &self,
        metadata: &PostMetadata,
        container: &Path,
        assets: &[PathBuf],
    ) -> Result<PathBuf> {
        let metadata_path = if container.is_dir() {
            container.join(&self.metadata_filename)
        } else {
            container.with_extension("json")
        };
        if let Some(parent) = metadata_path.parent() {
            tokio_fs::create_dir_all(parent).await?;
        }
        let doc = metadata_document(metadata, assets.iter().map(|p| path_to_string(p)).collect());
        let payload = serde_json::to_string_pretty(&doc)?;
        tokio_fs::write(&metadata_path, payload).await?;
        Ok(metadata_path)
    }

    pub async fn fetch_video_bytes(&self, url: &str, max_size_mb: Option<u64>) -> Result<Vec<u8>> {
        let headers = self.build_headers(VIDEO_HEADERS)?;
        self.download_into_memory(url, headers, max_size_mb).await
    }

    pub async fn fetch_image_bytes(&self, url: &str, max_size_mb: Option<u64>) -> Result<Vec<u8>> {
        let headers = self.build_headers(IMAGE_HEADERS)?;
        self.download_into_memory(url, headers, max_size_mb).await
    }

    async fn download_into_memory(
        &self,
        url: &str,
        headers: HeaderMap,
        max_size_mb: Option<u64>,
    ) -> Result<Vec<u8>> {
        let mut response = self.send_request(Method::GET, url, headers, None).await?;

        if let Some(max_mb) = max_size_mb {
            if let Some(content_length) = response.headers().get(CONTENT_LENGTH) {
                if let Ok(size_str) = content_length.to_str() {
                    if let Ok(size_bytes) = size_str.parse::<u64>() {
                        let size_mb = size_bytes / (1024 * 1024);
                        if size_mb > max_mb {
                            return Err(anyhow!(
                                "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                                size_bytes as f64 / (1024.0 * 1024.0),
                                max_mb
                            ));
                        }
                    }
                }
            }
        }

        let mut buffer = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            let chunk_size = chunk.len() as u64;
            if let Some(max_mb) = max_size_mb {
                let current_size_mb = (buffer.len() as u64 + chunk_size) / (1024 * 1024);
                if current_size_mb > max_mb {
                    return Err(anyhow!(
                        "Размер файла ({:.2} МБ) превышает максимально допустимый размер ({} МБ)",
                        (buffer.len() as u64 + chunk_size) as f64 / (1024.0 * 1024.0),
                        max_mb
                    ));
                }
            }
            buffer.extend_from_slice(&chunk);
        }
        Ok(buffer)
    }
}

fn insert_header(headers: &mut HeaderMap, key: &str, value: &str) -> Result<()> {
    let name = HeaderName::from_bytes(key.as_bytes())
        .with_context(|| format!("invalid header name: {}", key))?;
    let val = HeaderValue::from_str(value)
        .with_context(|| format!("invalid header value for {}: {}", key, value))?;
    headers.insert(name, val);
    Ok(())
}
