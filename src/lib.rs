pub mod cli;
pub mod client;
pub mod config;
pub mod constants;
pub mod metadata;

use anyhow::{anyhow, Result};
use client::InstagramClient;
use config::{InstagramProfile, RuntimeConfig};
use metadata::{extract_post_metadata, metadata_document, PostMetadata};
use serde_json::to_string_pretty;
use std::path::{Path, PathBuf};

const DEFAULT_OUTPUT_ROOT: &str = "downloads";

#[cfg(feature = "python")]
use pyo3::prelude::*;
#[cfg(feature = "python")]
use pyo3::{pymodule, Bound};

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub url: String,
    pub output: Option<PathBuf>,
    pub skip_check: bool,
    pub output_root: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub runtime_config: Option<RuntimeConfig>,
    pub max_size_mb: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct DownloadOutcome {
    pub metadata_path: PathBuf,
    pub assets: Vec<PathBuf>,
    pub metadata: PostMetadata,
}

#[derive(Debug, Clone)]
pub struct BinaryAsset {
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct DownloadBinaryOutcome {
    pub metadata_json: String,
    pub assets: Vec<BinaryAsset>,
    pub metadata: PostMetadata,
}

struct PreparedDownload {
    client: InstagramClient,
    metadata: PostMetadata,
    _output_root: PathBuf,
    resolved_output: PathBuf,
}

pub async fn execute_download(request: DownloadRequest) -> Result<DownloadOutcome> {
    let PreparedDownload {
        client,
        metadata,
        _output_root: _,
        resolved_output,
    } = prepare_download(&request, true).await?;

    // Определяем max_size_mb: приоритет у request, затем у config клиента
    let max_size_mb = request.max_size_mb.or_else(|| client.max_size_mb());

    let mut assets = Vec::new();
    let container_path = if metadata.media_type == "video" {
        let target = finalize_video_target(&resolved_output);
        if let Some(video_info) = metadata.video_urls.first() {
            let video_path = client
                .download_video(&video_info.url, &target, max_size_mb)
                .await?;
            assets.push(video_path.clone());
            video_path
        } else {
            return Err(anyhow!("Нет URL для скачивания видео"));
        }
    } else if metadata.media_type == "photo" {
        let dir_path = finalize_photo_directory(&resolved_output);
        if !metadata.image_urls.is_empty() {
            let photos = client
                .download_images(&metadata.image_urls, &dir_path, max_size_mb)
                .await?;
            assets.extend(photos.iter().cloned());
        }
        dir_path
    } else {
        return Err(anyhow!("Неизвестный тип медиа: {}", metadata.media_type));
    };

    let metadata_path = client
        .persist_metadata(&metadata, &container_path, &assets)
        .await?;

    Ok(DownloadOutcome {
        metadata_path,
        assets,
        metadata,
    })
}

pub async fn execute_download_binary(request: DownloadRequest) -> Result<DownloadBinaryOutcome> {
    let PreparedDownload {
        client,
        metadata,
        _output_root: _,
        resolved_output,
    } = prepare_download(&request, false).await?;

    // Определяем max_size_mb: приоритет у request, затем у config клиента
    let max_size_mb = request.max_size_mb.or_else(|| client.max_size_mb());

    let mut assets = Vec::new();
    let mut metadata_assets = Vec::new();
    let _container_path = if metadata.media_type == "video" {
        let target = finalize_video_target(&resolved_output);
        if let Some(video_info) = metadata.video_urls.first() {
            let bytes = client
                .fetch_video_bytes(&video_info.url, max_size_mb)
                .await?;
            metadata_assets.push(target.to_string_lossy().into_owned());
            assets.push(BinaryAsset {
                filename: target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| metadata.post_id.clone()),
                bytes,
            });
            target
        } else {
            return Err(anyhow!("Нет URL для скачивания видео"));
        }
    } else if metadata.media_type == "photo" {
        let dir_path = finalize_photo_directory(&resolved_output);
        for (idx, url) in metadata.image_urls.iter().enumerate() {
            // Пропускаем невалидные URL
            if !url.starts_with("http://") && !url.starts_with("https://") {
                continue;
            }

            // Безопасное извлечение расширения
            let extension = if url.starts_with("http://") || url.starts_with("https://") {
                if let Ok(parsed_url) = url::Url::parse(url) {
                    std::path::Path::new(parsed_url.path())
                        .extension()
                        .map(|ext| ext.to_string_lossy().to_string())
                        .unwrap_or_else(|| "jpg".into())
                } else {
                    // Если не удалось распарсить, пробуем извлечь из пути напрямую
                    url.split('?')
                        .next()
                        .and_then(|path| std::path::Path::new(path).extension())
                        .map(|ext| ext.to_string_lossy().to_string())
                        .unwrap_or_else(|| "jpg".into())
                }
            } else {
                // Относительный URL - пробуем извлечь расширение из пути
                url.split('?')
                    .next()
                    .and_then(|path| std::path::Path::new(path).extension())
                    .map(|ext| ext.to_string_lossy().to_string())
                    .unwrap_or_else(|| "jpg".into())
            };
            let cleaned = extension.trim_start_matches('.');
            let ext = if cleaned.is_empty() { "jpg" } else { cleaned };
            let file_path = dir_path.join(format!("{:02}.{}", idx + 1, ext));
            let bytes = client.fetch_image_bytes(url, max_size_mb).await?;
            metadata_assets.push(file_path.to_string_lossy().into_owned());
            assets.push(BinaryAsset {
                filename: file_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("{:02}.{}", idx + 1, ext)),
                bytes,
            });
        }
        dir_path
    } else {
        return Err(anyhow!("Неизвестный тип медиа: {}", metadata.media_type));
    };

    let doc = metadata_document(&metadata, metadata_assets);
    let metadata_json = to_string_pretty(&doc)?;

    Ok(DownloadBinaryOutcome {
        metadata_json,
        assets,
        metadata,
    })
}

async fn prepare_download(
    request: &DownloadRequest,
    ensure_output_dir: bool,
) -> Result<PreparedDownload> {
    let explicit_root = request
        .output_root
        .as_ref()
        .map(|path| canonicalize_or(path.clone()));
    let fallback_root = explicit_root
        .clone()
        .unwrap_or_else(|| canonicalize_or(PathBuf::from(DEFAULT_OUTPUT_ROOT)));

    let mut config = if let Some(cfg) = request.runtime_config.clone() {
        cfg
    } else {
        RuntimeConfig::load_for_with_path::<InstagramProfile>(
            fallback_root.clone(),
            request.config_path.clone(),
        )?
    };

    if let Some(custom_root) = explicit_root {
        config.output_dir = custom_root;
    } else if config.output_dir.as_os_str().is_empty() {
        config.output_dir = fallback_root.clone();
    } else {
        config.output_dir = canonicalize_or(config.output_dir.clone());
    }

    let output_root = config.output_dir.clone();

    let mut client = InstagramClient::new(config, ensure_output_dir)?;
    let desktop_html = client.fetch_initial_page(&request.url, false).await?;
    let metadata = match extract_post_metadata(&desktop_html, &request.url) {
        Ok(meta) => meta,
        Err(_) => {
            let mobile_html = client.fetch_initial_page(&request.url, true).await?;
            extract_post_metadata(&mobile_html, &request.url)?
        }
    };

    let resolved_output = resolve_path(&output_root, request.output.as_ref(), &metadata);

    Ok(PreparedDownload {
        client,
        metadata,
        _output_root: output_root,
        resolved_output,
    })
}

fn finalize_video_target(resolved_output: &Path) -> PathBuf {
    if resolved_output.extension().is_some() {
        resolved_output.to_path_buf()
    } else {
        resolved_output.with_extension("mp4")
    }
}

fn finalize_photo_directory(resolved_output: &Path) -> PathBuf {
    if resolved_output.extension().is_some() {
        resolved_output.with_extension("")
    } else {
        resolved_output.to_path_buf()
    }
}

fn canonicalize_or(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

fn resolve_path(base: &Path, candidate: Option<&PathBuf>, metadata: &PostMetadata) -> PathBuf {
    let default = if metadata.media_type == "video" {
        base.join(format!("{}.mp4", metadata.post_id))
    } else {
        base.join(&metadata.post_id)
    };
    match candidate {
        Some(path) if path.is_absolute() => path.clone(),
        Some(path) => base.join(path),
        None => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use metadata::{PostMetadata, VideoUrl};
    use std::path::PathBuf;

    fn make_video_meta(id: &str) -> PostMetadata {
        PostMetadata {
            media_type: "video".to_string(),
            page_url: String::new(),
            description: String::new(),
            author: "user".to_string(),
            post_id: id.to_string(),
            video_urls: vec![VideoUrl {
                url: "https://cdn.example.com/v.mp4".to_string(),
                video_type: None,
                priority: 1,
            }],
            image_urls: vec![],
            music_url: None,
            music_title: None,
            music_cover_url: None,
            like_count: None,
            share_count: None,
            view_count: None,
            reply_count: None,
            comment_count: None,
            repost_count: None,
            quote_count: None,
            author_avatar: None,
        }
    }

    fn make_photo_meta(id: &str) -> PostMetadata {
        PostMetadata {
            media_type: "photo".to_string(),
            video_urls: vec![],
            ..make_video_meta(id)
        }
    }

    #[test]
    fn video_target_adds_mp4() {
        assert_eq!(
            finalize_video_target(&PathBuf::from("/tmp/vid")),
            PathBuf::from("/tmp/vid.mp4")
        );
    }

    #[test]
    fn video_target_keeps_extension() {
        let p = PathBuf::from("/tmp/vid.mp4");
        assert_eq!(finalize_video_target(&p), p);
    }

    #[test]
    fn photo_dir_strips_extension() {
        assert_eq!(
            finalize_photo_directory(&PathBuf::from("/tmp/post.jpg")),
            PathBuf::from("/tmp/post")
        );
    }

    #[test]
    fn photo_dir_unchanged_no_extension() {
        let p = PathBuf::from("/tmp/post");
        assert_eq!(finalize_photo_directory(&p), p);
    }

    #[test]
    fn resolve_path_default_video() {
        let base = PathBuf::from("/tmp/dl");
        let meta = make_video_meta("ABC123");
        assert_eq!(
            resolve_path(&base, None, &meta),
            PathBuf::from("/tmp/dl/ABC123.mp4")
        );
    }

    #[test]
    fn resolve_path_default_photo() {
        let base = PathBuf::from("/tmp/dl");
        let meta = make_photo_meta("ABC123");
        assert_eq!(
            resolve_path(&base, None, &meta),
            PathBuf::from("/tmp/dl/ABC123")
        );
    }

    #[test]
    fn resolve_path_absolute_candidate() {
        let base = PathBuf::from("/tmp/dl");
        let candidate = PathBuf::from("/abs/output.mp4");
        let meta = make_video_meta("X");
        assert_eq!(
            resolve_path(&base, Some(&candidate), &meta),
            PathBuf::from("/abs/output.mp4")
        );
    }

    #[test]
    fn resolve_path_relative_candidate() {
        let base = PathBuf::from("/tmp/dl");
        let candidate = PathBuf::from("my.mp4");
        let meta = make_video_meta("X");
        assert_eq!(
            resolve_path(&base, Some(&candidate), &meta),
            PathBuf::from("/tmp/dl/my.mp4")
        );
    }
}

#[cfg(feature = "python")]
mod python_api {
    use super::*;
    use anyhow::Error;
    use pyo3::{
        exceptions::PyRuntimeError,
        types::{PyAny, PyBytes, PyDict, PyModule},
        wrap_pyfunction, Bound, Py,
    };
    use serde_json::Value;
    use std::{collections::HashMap, path::PathBuf};

    fn to_py_err(err: Error) -> PyErr {
        PyRuntimeError::new_err(err.to_string())
    }

    #[pyclass]
    pub struct PyDownloadOutcome {
        #[pyo3(get)]
        metadata_path: String,
        #[pyo3(get)]
        assets: Vec<String>,
        #[pyo3(get)]
        media_type: String,
        #[pyo3(get)]
        author: String,
        #[pyo3(get)]
        post_id: String,
    }

    impl From<DownloadOutcome> for PyDownloadOutcome {
        fn from(outcome: DownloadOutcome) -> Self {
            PyDownloadOutcome {
                metadata_path: outcome.metadata_path.to_string_lossy().into_owned(),
                assets: outcome
                    .assets
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect(),
                media_type: outcome.metadata.media_type.clone(),
                author: outcome.metadata.author.clone(),
                post_id: outcome.metadata.post_id.clone(),
            }
        }
    }

    #[pyclass]
    #[derive(Clone)]
    pub struct PyBinaryAsset {
        #[pyo3(get)]
        filename: String,
        bytes: Vec<u8>,
    }

    #[pymethods]
    impl PyBinaryAsset {
        #[getter]
        fn content<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
            Ok(PyBytes::new_bound(py, &self.bytes))
        }
    }

    impl From<BinaryAsset> for PyBinaryAsset {
        fn from(asset: BinaryAsset) -> Self {
            PyBinaryAsset {
                filename: asset.filename,
                bytes: asset.bytes,
            }
        }
    }

    #[pyclass]
    pub struct PyBinaryDownloadOutcome {
        #[pyo3(get)]
        metadata_json: String,
        #[pyo3(get)]
        media_type: String,
        #[pyo3(get)]
        author: String,
        #[pyo3(get)]
        post_id: String,
        #[pyo3(get)]
        assets: Vec<PyBinaryAsset>,
    }

    impl PyBinaryDownloadOutcome {
        fn from_outcome(outcome: DownloadBinaryOutcome) -> Self {
            PyBinaryDownloadOutcome {
                metadata_json: outcome.metadata_json,
                media_type: outcome.metadata.media_type,
                author: outcome.metadata.author,
                post_id: outcome.metadata.post_id,
                assets: outcome
                    .assets
                    .into_iter()
                    .map(PyBinaryAsset::from)
                    .collect(),
            }
        }
    }

    #[pyclass(name = "RuntimeConfig")]
    #[derive(Clone)]
    pub struct PyRuntimeConfig {
        pub(crate) inner: RuntimeConfig,
    }

    #[pymethods]
    impl PyRuntimeConfig {
        #[staticmethod]
        #[pyo3(signature = (path=None, output_root=None))]
        pub fn load(path: Option<String>, output_root: Option<String>) -> PyResult<Self> {
            let root = output_root
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_OUTPUT_ROOT));
            let config = RuntimeConfig::load_for_with_path::<InstagramProfile>(
                root,
                path.map(PathBuf::from),
            )
            .map_err(to_py_err)?;
            Ok(Self { inner: config })
        }

        #[staticmethod]
        #[pyo3(signature = (data, output_root=None))]
        pub fn from_dict(
            py: Python<'_>,
            data: &Bound<'_, PyAny>,
            output_root: Option<String>,
        ) -> PyResult<Self> {
            let json_mod = PyModule::import_bound(py, "json")?;
            let dumped: String = json_mod
                .call_method1("dumps", (data.to_object(py),))?
                .extract()?;
            let value: Value = serde_json::from_str(&dumped)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
            let root = output_root
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_OUTPUT_ROOT));
            Ok(Self {
                inner: RuntimeConfig::from_raw_value_for::<InstagramProfile>(root, value),
            })
        }

        #[getter]
        fn cookies(&self) -> HashMap<String, String> {
            self.inner.cookies.clone()
        }

        #[setter]
        fn set_cookies(&mut self, cookies: HashMap<String, String>) {
            self.inner.cookies = cookies;
        }

        #[getter]
        fn desktop_user_agents(&self) -> Vec<String> {
            self.inner.desktop_user_agents.clone()
        }

        #[setter]
        fn set_desktop_user_agents(&mut self, agents: Vec<String>) {
            self.inner.desktop_user_agents = agents;
        }

        #[getter]
        fn mobile_user_agents(&self) -> Vec<String> {
            self.inner.mobile_user_agents.clone()
        }

        #[setter]
        fn set_mobile_user_agents(&mut self, agents: Vec<String>) {
            self.inner.mobile_user_agents = agents;
        }

        #[getter]
        fn proxies(&self) -> Vec<String> {
            self.inner.proxies.clone()
        }

        #[setter]
        fn set_proxies(&mut self, proxies: Vec<String>) {
            self.inner.proxies = proxies;
        }

        #[getter]
        fn max_retries(&self) -> u32 {
            self.inner.max_retries
        }

        #[setter]
        fn set_max_retries(&mut self, retries: u32) {
            self.inner.max_retries = retries;
        }

        #[getter]
        fn retry_backoff(&self) -> f32 {
            self.inner.retry_backoff
        }

        #[setter]
        fn set_retry_backoff(&mut self, backoff: f32) {
            self.inner.retry_backoff = backoff;
        }

        #[getter]
        fn request_timeout(&self) -> f32 {
            self.inner.request_timeout
        }

        #[setter]
        fn set_request_timeout(&mut self, timeout: f32) {
            self.inner.request_timeout = timeout;
        }

        #[getter]
        fn output_dir(&self) -> String {
            self.inner.output_dir.to_string_lossy().into_owned()
        }

        #[setter]
        fn set_output_dir(&mut self, value: String) {
            self.inner.output_dir = PathBuf::from(value);
        }

        #[getter]
        fn accept_language(&self) -> String {
            self.inner.accept_language.clone()
        }

        #[setter]
        fn set_accept_language(&mut self, value: String) {
            self.inner.accept_language = value;
        }

        #[getter]
        fn metadata_filename(&self) -> String {
            self.inner.metadata_filename.clone()
        }

        #[setter]
        fn set_metadata_filename(&mut self, value: String) {
            self.inner.metadata_filename = value;
        }

        #[getter]
        fn max_size_mb(&self) -> Option<u64> {
            self.inner.max_size_mb
        }

        #[setter]
        fn set_max_size_mb(&mut self, value: Option<u64>) {
            self.inner.max_size_mb = value;
        }

        pub fn to_dict(&self, py: Python<'_>) -> PyResult<PyObject> {
            let dict = PyDict::new_bound(py);
            dict.set_item("cookies", self.inner.cookies.clone())?;
            dict.set_item(
                "desktop_user_agents",
                self.inner.desktop_user_agents.clone(),
            )?;
            dict.set_item("mobile_user_agents", self.inner.mobile_user_agents.clone())?;
            dict.set_item("proxies", self.inner.proxies.clone())?;
            dict.set_item("max_retries", self.inner.max_retries)?;
            dict.set_item("retry_backoff", self.inner.retry_backoff)?;
            dict.set_item("request_timeout", self.inner.request_timeout)?;
            dict.set_item(
                "output_dir",
                self.inner.output_dir.to_string_lossy().to_string(),
            )?;
            dict.set_item("accept_language", self.inner.accept_language.clone())?;
            dict.set_item("metadata_filename", self.inner.metadata_filename.clone())?;
            dict.set_item("max_size_mb", self.inner.max_size_mb)?;
            Ok(dict.unbind().into_py(py))
        }
    }

    #[pyfunction]
    #[pyo3(signature = (path=None, output_root=None))]
    pub fn load_config(
        path: Option<String>,
        output_root: Option<String>,
    ) -> PyResult<PyRuntimeConfig> {
        PyRuntimeConfig::load(path, output_root)
    }

    #[pyfunction(signature = (url, output=None, skip_check=false, output_root=None, config_path=None, config=None, max_size_mb=None))]
    pub fn download_as_files(
        py: Python<'_>,
        url: String,
        output: Option<String>,
        skip_check: bool,
        output_root: Option<String>,
        config_path: Option<String>,
        config: Option<Py<PyRuntimeConfig>>,
        max_size_mb: Option<u64>,
    ) -> PyResult<PyDownloadOutcome> {
        let request = build_request_from_py(
            py,
            url,
            output,
            skip_check,
            output_root,
            config_path,
            config,
            max_size_mb,
        );
        let runtime =
            tokio::runtime::Runtime::new().map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        let outcome = runtime
            .block_on(execute_download(request))
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        Ok(PyDownloadOutcome::from(outcome))
    }

    #[pyfunction(signature = (url, output=None, skip_check=false, output_root=None, config_path=None, config=None, max_size_mb=None))]
    pub fn download_as_binary(
        py: Python<'_>,
        url: String,
        output: Option<String>,
        skip_check: bool,
        output_root: Option<String>,
        config_path: Option<String>,
        config: Option<Py<PyRuntimeConfig>>,
        max_size_mb: Option<u64>,
    ) -> PyResult<PyBinaryDownloadOutcome> {
        let request = build_request_from_py(
            py,
            url,
            output,
            skip_check,
            output_root,
            config_path,
            config,
            max_size_mb,
        );
        let runtime =
            tokio::runtime::Runtime::new().map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        let outcome = runtime
            .block_on(execute_download_binary(request))
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        Ok(PyBinaryDownloadOutcome::from_outcome(outcome))
    }

    pub fn init_module(_: Python<'_>, module: &Bound<'_, PyModule>) -> PyResult<()> {
        module.add_class::<PyDownloadOutcome>()?;
        module.add_class::<PyBinaryAsset>()?;
        module.add_class::<PyBinaryDownloadOutcome>()?;
        module.add_class::<PyRuntimeConfig>()?;
        module.add_function(wrap_pyfunction!(download_as_files, module)?)?;
        module.add_function(wrap_pyfunction!(download_as_binary, module)?)?;
        module.add_function(wrap_pyfunction!(load_config, module)?)?;
        Ok(())
    }

    fn build_request_from_py(
        py: Python<'_>,
        url: String,
        output: Option<String>,
        skip_check: bool,
        output_root: Option<String>,
        config_path: Option<String>,
        config: Option<Py<PyRuntimeConfig>>,
        max_size_mb: Option<u64>,
    ) -> DownloadRequest {
        let runtime_config = config.as_ref().map(|cfg| cfg.borrow(py).inner.clone());
        DownloadRequest {
            url,
            output: output.map(PathBuf::from),
            skip_check,
            output_root: output_root.map(PathBuf::from),
            config_path: config_path.map(PathBuf::from),
            runtime_config,
            max_size_mb,
        }
    }
}

#[cfg(feature = "python")]
#[pymodule]
fn insave_core(py: Python<'_>, module: &Bound<'_, PyModule>) -> PyResult<()> {
    python_api::init_module(py, module)
}
