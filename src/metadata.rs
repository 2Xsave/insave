use anyhow::{anyhow, Result};
use chrono::Utc;
use lazy_static::lazy_static;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

lazy_static! {
    static ref JSON_SCRIPT_RE: Regex =
        Regex::new(r#"<script[^>]*type=["']application/json["'][^>]*>(?P<payload>.*?)</script>"#)
            .unwrap();
    static ref REEL_CODE_RE: Regex = Regex::new(r"/reel/([A-Za-z0-9_-]+)").unwrap();
    static ref POST_CODE_RE: Regex = Regex::new(r"/p/([A-Za-z0-9_-]+)").unwrap();
}

fn extract_code_from_url(url: &str) -> Option<String> {
    // Пробуем сначала /reel/, потом /p/
    REEL_CODE_RE
        .captures(url)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_string())
        .or_else(|| {
            POST_CODE_RE
                .captures(url)
                .and_then(|caps| caps.get(1))
                .map(|m| m.as_str().to_string())
        })
}

#[derive(Debug, Clone, Serialize)]
pub struct MetadataDocument {
    pub media_type: String,
    pub author: String,
    pub post_id: String,
    pub page_url: String,
    pub description: String,
    pub music: Option<MusicInfo>,
    pub assets: Vec<String>,
    pub downloaded_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub like_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repost_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MusicInfo {
    pub title: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PostMetadata {
    pub media_type: String,
    pub page_url: String,
    pub description: String,
    pub author: String,
    pub post_id: String,
    pub video_urls: Vec<VideoUrl>,
    pub image_urls: Vec<String>,
    pub music_url: Option<String>,
    pub music_title: Option<String>,
    pub music_cover_url: Option<String>,
    pub like_count: Option<u64>,
    pub share_count: Option<u64>,
    pub view_count: Option<u64>,
    pub reply_count: Option<u64>,
    pub comment_count: Option<u64>,
    pub repost_count: Option<u64>,
    pub quote_count: Option<u64>,
    pub author_avatar: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VideoUrl {
    pub url: String,
    pub video_type: Option<u64>,
    pub priority: u64,
}

pub fn normalize_instagram_url(raw_url: &str) -> String {
    // 1. Убираем экранированные слеши
    let mut url = raw_url.replace("\\/", "/");

    // 2. Декодируем все \uXXXX последовательности во ВСЕМ URL (включая query параметры!)
    // Это важно, так как в query параметрах могут быть \u00253D (что является %3D)
    let mut result = String::new();
    let mut chars = url.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'u') {
            // Пропускаем \u
            chars.next();
            // Читаем 4 hex символа
            let mut hex_str = String::new();
            for _ in 0..4 {
                if let Some(h) = chars.next() {
                    hex_str.push(h);
                } else {
                    break;
                }
            }
            if let Ok(code) = u32::from_str_radix(&hex_str, 16) {
                if let Some(decoded) = char::from_u32(code) {
                    result.push(decoded);
                } else {
                    // Если не удалось декодировать, оставляем как есть
                    result.push_str(&format!("\\u{}", hex_str));
                }
            } else {
                result.push_str(&format!("\\u{}", hex_str));
            }
        } else {
            result.push(ch);
        }
    }
    url = result;

    // 3. Декодируем percent encoding во ВСЕМ URL (включая query параметры)
    // Это декодирует %3D -> =, %2F -> / и т.д.
    percent_encoding::percent_decode_str(&url)
        .decode_utf8_lossy()
        .to_string()
}

pub fn extract_json_scripts(html: &str) -> Vec<Value> {
    let mut json_data = Vec::new();
    for cap in JSON_SCRIPT_RE.captures_iter(html) {
        if let Some(payload) = cap.name("payload") {
            if let Ok(data) = serde_json::from_str::<Value>(payload.as_str().trim()) {
                json_data.push(data);
            }
        }
    }
    json_data
}

fn deep_search_video_versions(obj: &Value, current_path: &str, depth: usize) -> Vec<VideoUrl> {
    if depth > 20 {
        return Vec::new();
    }

    let mut found = Vec::new();

    match obj {
        Value::Object(map) => {
            if let Some(video_versions) = map.get("video_versions") {
                if let Some(versions_array) = video_versions.as_array() {
                    for (_idx, version) in versions_array.iter().enumerate() {
                        if let Some(version_obj) = version.as_object() {
                            if let Some(url_value) = version_obj.get("url") {
                                if let Some(url_str) = url_value.as_str() {
                                    let normalized_url = normalize_instagram_url(url_str);
                                    // Для video_versions всегда считаем это видео (как в threads_parser.py)
                                    if normalized_url.starts_with("http")
                                        && (normalized_url.contains(".mp4")
                                            || normalized_url.contains("cdninstagram")
                                            || normalized_url.contains("o1/v/t2/f2/m"))
                                    {
                                        let video_type =
                                            version_obj.get("type").and_then(|v| v.as_u64());
                                        // Приоритет: чем больше video_type, тем лучше (103 > 102 > 101)
                                        let priority = 10 + video_type.unwrap_or(0);
                                        found.push(VideoUrl {
                                            url: normalized_url,
                                            video_type,
                                            priority,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Рекурсивно ищем в значениях
            for (key, value) in map {
                if key != "video_versions" {
                    if value.is_object() || value.is_array() {
                        let new_path = if current_path.is_empty() {
                            key.clone()
                        } else {
                            format!("{}.{}", current_path, key)
                        };
                        found.extend(deep_search_video_versions(value, &new_path, depth + 1));
                    }
                }
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if item.is_object() || item.is_array() {
                    let new_path = if current_path.is_empty() {
                        format!("[{}]", idx)
                    } else {
                        format!("{}[{}]", current_path, idx)
                    };
                    found.extend(deep_search_video_versions(item, &new_path, depth + 1));
                }
            }
        }
        _ => {}
    }

    found
}

fn deep_search_image_versions(obj: &Value, current_path: &str, depth: usize) -> Vec<String> {
    if depth > 20 {
        return Vec::new();
    }

    let mut found = Vec::new();

    match obj {
        Value::Object(map) => {
            // Ищем image_versions2.candidates (основная структура для Threads)
            if let Some(image_versions2) = map.get("image_versions2") {
                if let Some(iv2_obj) = image_versions2.as_object() {
                    if let Some(candidates) = iv2_obj.get("candidates") {
                        if let Some(candidates_array) = candidates.as_array() {
                            // Выбираем кандидата с максимальным width (лучшее качество)
                            let mut best_candidate: Option<String> = None;
                            let mut max_width = 0;
                            for candidate in candidates_array.iter() {
                                if let Some(candidate_obj) = candidate.as_object() {
                                    let width = candidate_obj
                                        .get("width")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0);
                                    if let Some(url_value) = candidate_obj.get("url") {
                                        if let Some(url_str) = url_value.as_str() {
                                            let normalized = normalize_instagram_url(url_str);
                                            // Для image_versions2.candidates всегда считаем это изображением
                                            // image_versions2.candidates уже валидные изображения из поста
                                            // Исключаем только очень маленькие изображения (меньше 200px) - это могут быть аватары
                                            // НО: если это единственное изображение (max_width == 0), берем его
                                            if normalized.starts_with("http") {
                                                // Дополнительная проверка: исключаем аватары по URL
                                                let url_lower = normalized.to_lowercase();
                                                let is_avatar = url_lower.contains("t51.2885-19")
                                                    || url_lower.contains("profile_pic");

                                                if !is_avatar {
                                                    // Если это первое изображение или размер >= 200px, берем его
                                                    if width >= 200 || max_width == 0 {
                                                        if width > max_width {
                                                            max_width = width;
                                                            best_candidate = Some(normalized);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(url) = best_candidate {
                                found.push(url);
                            }
                        }
                    }
                }
            }

            // Ищем image_versions (аналогично video_versions)
            if let Some(image_versions) = map.get("image_versions") {
                if let Some(versions_array) = image_versions.as_array() {
                    for version in versions_array.iter() {
                        if let Some(version_obj) = version.as_object() {
                            // Ищем URL в candidates или url
                            if let Some(candidates) = version_obj.get("candidates") {
                                if let Some(candidates_array) = candidates.as_array() {
                                    // Выбираем кандидата с максимальным width (лучшее качество)
                                    let mut best_candidate: Option<String> = None;
                                    let mut max_width = 0;
                                    for candidate in candidates_array.iter() {
                                        if let Some(candidate_obj) = candidate.as_object() {
                                            let width = candidate_obj
                                                .get("width")
                                                .and_then(|v| v.as_u64())
                                                .unwrap_or(0);
                                            if let Some(url_value) = candidate_obj.get("url") {
                                                if let Some(url_str) = url_value.as_str() {
                                                    let normalized =
                                                        normalize_instagram_url(url_str);
                                                    if normalized.starts_with("http")
                                                        && is_image_url(&normalized)
                                                    {
                                                        if width > max_width {
                                                            max_width = width;
                                                            best_candidate = Some(normalized);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(url) = best_candidate {
                                        found.push(url);
                                    }
                                }
                            }
                            if let Some(url_value) = version_obj.get("url") {
                                if let Some(url_str) = url_value.as_str() {
                                    let normalized = normalize_instagram_url(url_str);
                                    if normalized.starts_with("http") && is_image_url(&normalized) {
                                        found.push(normalized);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Ищем imagePost.images (как в ttsave_core)
            if let Some(image_post) = map.get("imagePost") {
                if let Some(images) = image_post.get("images") {
                    if let Some(images_array) = images.as_array() {
                        for img in images_array.iter() {
                            if let Some(img_obj) = img.as_object() {
                                // Ищем imageURL
                                if let Some(image_url) = img_obj.get("imageURL") {
                                    if let Some(url_str) = image_url.as_str() {
                                        let normalized = normalize_instagram_url(url_str);
                                        if normalized.starts_with("http")
                                            && is_image_url(&normalized)
                                        {
                                            found.push(normalized);
                                        }
                                    } else if let Some(url_obj) = image_url.as_object() {
                                        // imageURL может быть объектом с urlList
                                        if let Some(url_list) = url_obj.get("urlList") {
                                            if let Some(list_array) = url_list.as_array() {
                                                if let Some(first_url) = list_array.first() {
                                                    if let Some(url_str) = first_url.as_str() {
                                                        let normalized =
                                                            normalize_instagram_url(url_str);
                                                        if normalized.starts_with("http")
                                                            && is_image_url(&normalized)
                                                        {
                                                            found.push(normalized);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Ищем carousel_media (карусель изображений)
            if let Some(carousel_media) = map.get("carousel_media") {
                if let Some(carousel_array) = carousel_media.as_array() {
                    for item in carousel_array.iter() {
                        // Ищем image_versions2 в каждом элементе карусели
                        if let Some(item_obj) = item.as_object() {
                            if let Some(image_versions2) = item_obj.get("image_versions2") {
                                if let Some(iv2_obj) = image_versions2.as_object() {
                                    if let Some(candidates) = iv2_obj.get("candidates") {
                                        if let Some(candidates_array) = candidates.as_array() {
                                            // Выбираем лучшее качество для каждого элемента карусели
                                            let mut best_candidate: Option<String> = None;
                                            let mut max_width = 0;
                                            for candidate in candidates_array.iter() {
                                                if let Some(candidate_obj) = candidate.as_object() {
                                                    let width = candidate_obj
                                                        .get("width")
                                                        .and_then(|v| v.as_u64())
                                                        .unwrap_or(0);
                                                    if let Some(url_value) =
                                                        candidate_obj.get("url")
                                                    {
                                                        if let Some(url_str) = url_value.as_str() {
                                                            let normalized =
                                                                normalize_instagram_url(url_str);
                                                            // Строгая фильтрация для карусели
                                                            if normalized.starts_with("http")
                                                                && is_image_url(&normalized)
                                                            {
                                                                // Дополнительная проверка: исключаем очень маленькие изображения (аватары)
                                                                if width >= 200 || max_width == 0 {
                                                                    if width > max_width {
                                                                        max_width = width;
                                                                        best_candidate =
                                                                            Some(normalized);
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if let Some(url) = best_candidate {
                                                found.push(url);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // Также рекурсивно ищем в других местах элемента карусели
                        found.extend(deep_search_image_versions(item, current_path, depth + 1));
                    }
                }
            }

            // Рекурсивно ищем в значениях, НО ИСКЛЮЧАЕМ связанные посты и другие элементы
            // Эти ключи могут содержать изображения из других постов, аватары и т.д.
            let excluded_keys = [
                "relatedPosts",
                "related_posts",
                "replies",
                "threadItems",
                "thread_items",
                "replyThreads",
                "reply_threads",
                "parentPost",
                "parent_post",
                "quotedPost",
                "quoted_post",
                "repost",
                "repostOf",
                "repost_of",
                "thread",
                "threads",
                "reply",
                "replies",
                "quoted",
                "quoted_post",
                "user",
                "users",
                "author",
                "authors", // Аватары пользователей
                "profile_pic_url",
                "profilePicUrl",
                "profile_picture",
                "hd_profile_pic_url_info",
                "facepile_top_likers",
                "top_likers", // Аватары лайкнувших
                "preview_comments",
                "comments", // Изображения в комментариях
                "related_media",
                "suggested_users",
                "suggestedPosts",
                "edge_media_to_parent_comment",
                "edge_media_to_comment", // Комментарии
                "edge_related_profiles",
                "edge_owner_to_timeline_media", // Связанные профили
                "edge_liked_by",
                "edge_media_preview_like", // Лайки
                "edge_media_to_caption",
                "edge_media_to_sponsor_user", // Дополнительная информация
            ];

            for (key, value) in map {
                // Пропускаем исключенные ключи (связанные посты)
                if excluded_keys.contains(&key.as_str()) {
                    continue;
                }

                if key != "image_versions"
                    && key != "image_versions2"
                    && key != "carousel_media"
                    && key != "video_versions"
                {
                    if value.is_object() || value.is_array() {
                        let new_path = if current_path.is_empty() {
                            key.clone()
                        } else {
                            format!("{}.{}", current_path, key)
                        };
                        found.extend(deep_search_image_versions(value, &new_path, depth + 1));
                    }
                }
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if item.is_object() || item.is_array() {
                    let new_path = if current_path.is_empty() {
                        format!("[{}]", idx)
                    } else {
                        format!("{}[{}]", current_path, idx)
                    };
                    found.extend(deep_search_image_versions(item, &new_path, depth + 1));
                }
            }
        }
        _ => {}
    }

    found
}

// Ищет объект media в структуре Instagram: xdt_api__v1__media__shortcode__web_info.items[0]
fn find_instagram_media_item(obj: &Value) -> Option<&Value> {
    match obj {
        Value::Object(map) => {
            // Ищем структуру xdt_api__v1__media__shortcode__web_info
            if let Some(api_data) = map.get("xdt_api__v1__media__shortcode__web_info") {
                if let Some(api_obj) = api_data.as_object() {
                    if let Some(items) = api_obj.get("items") {
                        if let Some(items_array) = items.as_array() {
                            // Берем первый элемент (основной пост)
                            return items_array.first();
                        }
                    }
                }
            }

            // Рекурсивно ищем в вложенных структурах
            for value in map.values() {
                if let Some(found) = find_instagram_media_item(value) {
                    return Some(found);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_instagram_media_item(item) {
                    return Some(found);
                }
            }
        }
        _ => {}
    }
    None
}

// Ищет объект media по структуре data.media.id или data.media.pk
// Возвращает сам объект media, а не путь
fn find_media_by_id<'a>(obj: &'a Value, target_post_id: &str, depth: usize) -> Option<&'a Value> {
    if depth > 20 {
        return None;
    }

    match obj {
        Value::Object(map) => {
            // Проверяем структуру data.media
            if let Some(data_obj) = map.get("data") {
                if let Some(data_map) = data_obj.as_object() {
                    if let Some(media_obj) = data_map.get("media") {
                        if let Some(media_map) = media_obj.as_object() {
                            // Проверяем id - он должен начинаться с post_id (формат "post_id_user_id")
                            let id_match = media_map
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(|id_str| id_str.starts_with(target_post_id))
                                .unwrap_or(false);

                            // Проверяем pk
                            let pk_match = media_map
                                .get("pk")
                                .map(|pk| {
                                    if let Some(pk_str) = pk.as_str() {
                                        pk_str == target_post_id
                                    } else if let Some(pk_num) = pk.as_u64() {
                                        pk_num.to_string() == target_post_id
                                    } else {
                                        false
                                    }
                                })
                                .unwrap_or(false);

                            if id_match || pk_match {
                                // Нашли нужный media объект
                                return Some(media_obj);
                            }
                        }
                    }
                }
            }

            // Рекурсивно ищем в значениях
            for value in map.values() {
                if let Some(found) = find_media_by_id(value, target_post_id, depth + 1) {
                    return Some(found);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter() {
                if let Some(found) = find_media_by_id(item, target_post_id, depth + 1) {
                    return Some(found);
                }
            }
        }
        _ => {}
    }

    None
}

// НОВАЯ УПРОЩЕННАЯ ЛОГИКА: Ищем медиа напрямую из data.media
// Но также делаем глубокий поиск video_versions на корневом уровне (как в threads_parser.py)
fn find_media_in_json_filtered(
    data: &Value,
    _path: &str,
    is_root: bool,
    _target_code: &Option<String>,
    target_post_id: &Option<String>,
) -> (Vec<VideoUrl>, Vec<String>) {
    let mut video_items = Vec::new();
    let mut image_items = Vec::new();

    // Сначала пытаемся найти через структуру Instagram: xdt_api__v1__media__shortcode__web_info.items[0]
    let mut media_obj = find_instagram_media_item(data);

    // Если не нашли через структуру Instagram, ищем по post_id
    if media_obj.is_none() {
        if let Some(post_id) = target_post_id {
            media_obj = find_media_by_id(data, post_id, 0);
        }
    }

    if let Some(media) = media_obj {
        if let Value::Object(media_map) = media {
            // Ищем video_versions в найденном media объекте
            if let Some(video_versions) = media_map.get("video_versions") {
                if let Some(versions_array) = video_versions.as_array() {
                    for version in versions_array.iter() {
                        if let Some(version_obj) = version.as_object() {
                            if let Some(url_value) = version_obj.get("url") {
                                if let Some(url_str) = url_value.as_str() {
                                    let normalized = normalize_instagram_url(url_str);
                                    // Для video_versions всегда считаем это видео (как в threads_parser.py)
                                    // В threads_parser.py проверяется только 'http' in video_url.lower()
                                    if normalized.starts_with("http") {
                                        let video_type =
                                            version_obj.get("type").and_then(|v| v.as_u64());
                                        let priority = 10 + video_type.unwrap_or(0);
                                        video_items.push(VideoUrl {
                                            url: normalized,
                                            video_type,
                                            priority,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Ищем carousel_media - это карусель изображений
            // ВАЖНО: carousel_media может существовать вместе с image_versions2
            // Если есть carousel_media, то это карусель, и нужно обработать все элементы
            if let Some(carousel_media) = media_map.get("carousel_media") {
                if let Some(carousel_array) = carousel_media.as_array() {
                    // Обрабатываем каждый элемент карусели
                    for item in carousel_array.iter() {
                        if let Some(item_obj) = item.as_object() {
                            // Ищем image_versions2 в каждом элементе карусели
                            if let Some(image_versions2) = item_obj.get("image_versions2") {
                                if let Some(iv2_obj) = image_versions2.as_object() {
                                    if let Some(candidates) = iv2_obj.get("candidates") {
                                        if let Some(candidates_array) = candidates.as_array() {
                                            // Выбираем лучшее качество для каждого элемента карусели
                                            let mut best_candidate: Option<String> = None;
                                            let mut max_width = 0;
                                            for candidate in candidates_array.iter() {
                                                if let Some(candidate_obj) = candidate.as_object() {
                                                    let width = candidate_obj
                                                        .get("width")
                                                        .and_then(|v| v.as_u64())
                                                        .unwrap_or(0);
                                                    if let Some(url_value) =
                                                        candidate_obj.get("url")
                                                    {
                                                        if let Some(url_str) = url_value.as_str() {
                                                            let normalized =
                                                                normalize_instagram_url(url_str);
                                                            // Для image_versions2.candidates из карусели всегда считаем это изображением
                                                            // Исключаем только аватары по URL и очень маленькие изображения
                                                            if normalized.starts_with("http") {
                                                                let url_lower =
                                                                    normalized.to_lowercase();
                                                                let is_avatar = url_lower
                                                                    .contains("t51.2885-19")
                                                                    || url_lower
                                                                        .contains("profile_pic");

                                                                if !is_avatar
                                                                    && (width >= 200
                                                                        || max_width == 0)
                                                                {
                                                                    if width > max_width {
                                                                        max_width = width;
                                                                        best_candidate =
                                                                            Some(normalized);
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if let Some(url) = best_candidate {
                                                image_items.push(url);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                // Если нет carousel_media, ищем image_versions2.candidates - это одиночное изображение поста
                if let Some(image_versions2) = media_map.get("image_versions2") {
                    if let Some(iv2_obj) = image_versions2.as_object() {
                        if let Some(candidates) = iv2_obj.get("candidates") {
                            if let Some(candidates_array) = candidates.as_array() {
                                // Выбираем кандидата с максимальным width (лучшее качество)
                                let mut best_candidate: Option<String> = None;
                                let mut max_width = 0;
                                for candidate in candidates_array.iter() {
                                    if let Some(candidate_obj) = candidate.as_object() {
                                        let width = candidate_obj
                                            .get("width")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0);
                                        if let Some(url_value) = candidate_obj.get("url") {
                                            if let Some(url_str) = url_value.as_str() {
                                                let normalized = normalize_instagram_url(url_str);
                                                // Для image_versions2.candidates всегда считаем это изображением
                                                // image_versions2.candidates уже валидные изображения из поста
                                                // Исключаем только очень маленькие изображения (меньше 200px) - это могут быть аватары
                                                // НО: если это единственное изображение (max_width == 0), берем его
                                                if normalized.starts_with("http") {
                                                    // Дополнительная проверка: исключаем аватары по URL
                                                    let url_lower = normalized.to_lowercase();
                                                    let is_avatar = url_lower
                                                        .contains("t51.2885-19")
                                                        || url_lower.contains("profile_pic");

                                                    if !is_avatar {
                                                        // Если это первое изображение или размер >= 200px, берем его
                                                        if width >= 200 || max_width == 0 {
                                                            if width > max_width {
                                                                max_width = width;
                                                                best_candidate = Some(normalized);
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(url) = best_candidate {
                                    image_items.push(url);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // ДОПОЛНИТЕЛЬНО: Глубокий поиск video_versions на корневом уровне (как в threads_parser.py)
    // Это нужно, потому что video_versions может быть глубоко вложен
    // Выполняем только если не нашли видео через data.media или если is_root
    if is_root && (video_items.is_empty() || target_post_id.is_none()) {
        let deep_videos = deep_search_video_versions(data, "", 0);
        // Добавляем только те видео, которых еще нет
        for deep_video in deep_videos {
            // Проверяем, нет ли уже такого видео (по base URL)
            let base_url = deep_video.url.split('?').next().unwrap_or(&deep_video.url);
            let exists = video_items.iter().any(|v| {
                let v_base = v.url.split('?').next().unwrap_or(&v.url);
                v_base == base_url
            });
            if !exists {
                video_items.push(deep_video);
            }
        }
    }

    // ДОПОЛНИТЕЛЬНО: Глубокий поиск изображений на корневом уровне
    // Выполняем только если не нашли изображения через media_obj
    if is_root && image_items.is_empty() {
        // Сначала пытаемся найти через структуру Instagram
        if let Some(instagram_media) = find_instagram_media_item(data) {
            // Ищем изображения только в найденном объекте Instagram
            let deep_images = deep_search_image_versions(instagram_media, "", 0);
            // Фильтруем изображения перед добавлением
            for deep_image in deep_images {
                let url_lower = deep_image.to_lowercase();
                // Исключаем аватары и миниатюры
                if !url_lower.contains("t51.2885-19")
                    && !url_lower.contains("profile_pic")
                    && !url_lower.contains("_s150x150")
                    && !url_lower.contains("_s320x320")
                    && !image_items.contains(&deep_image)
                {
                    image_items.push(deep_image);
                }
            }
        }
    }

    (video_items, image_items)
}

fn is_image_url(url: &str) -> bool {
    // Пропускаем относительные URL
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return false;
    }

    let url_lower = url.to_lowercase();

    // Исключаем статические ресурсы Instagram (иконки, эмодзи и т.д.)
    if url_lower.contains("static.cdninstagram.com") {
        return false;
    }

    // Исключаем аватары профилей
    if url_lower.contains("profile_pic")
        || url_lower.contains("profilepic")
        || url_lower.contains("profile-pic")
        || url_lower.contains("t51.2885-19") // Формат URL аватаров Instagram
        || (url_lower.contains("_s150x150") && url_lower.contains("t51.2885-19"))
    {
        return false;
    }

    // Исключаем миниатюры (любые размеры _sXXXxXXX)
    lazy_static! {
        static ref THUMBNAIL_RE: Regex = Regex::new(r"_s\d+x\d+").unwrap();
    }
    if THUMBNAIL_RE.is_match(&url_lower) {
        return false;
    }

    // Исключаем другие паттерны миниатюр
    if url_lower.contains("_p")
        && (url_lower.contains("x320") || url_lower.contains("x480") || url_lower.contains("x640"))
    {
        // Это может быть миниатюра в формате _p320x320, _p480x480 и т.д.
        // Но не исключаем все _p, так как это может быть часть пути
        if url_lower.contains("_p320x320")
            || url_lower.contains("_p480x480")
            || url_lower.contains("_p640x640")
        {
            return false;
        }
    }

    // Исключаем превью изображений
    if url_lower.contains("stp=dst-jpg")
        || url_lower.contains("thumbnail")
        || url_lower.contains("preview")
    {
        return false;
    }

    // Проверяем, что это реальное изображение из scontent
    // Формат: https://scontent-*.cdninstagram.com/v/t51.2885-15/...
    if url_lower.contains("scontent") && url_lower.contains("cdninstagram.com") {
        // Проверяем расширения изображений
        return url_lower.contains(".jpg")
            || url_lower.contains(".jpeg")
            || url_lower.contains(".png")
            || url_lower.contains(".webp")
            || url_lower.contains("/v/t51.2885-15/") // Формат URL изображений Instagram
            || url_lower.contains("/v/t51.29350-15/"); // Альтернативный формат
    }

    false
}

// Глубокий поиск view_count во всей структуре JSON
fn deep_search_view_count(obj: &Value) -> Option<u64> {
    match obj {
        Value::Object(map) => {
            // Проверяем все возможные поля просмотров
            if let Some(views) = map
                .get("view_count")
                .or_else(|| map.get("views_count"))
                .or_else(|| map.get("play_count"))
                .or_else(|| map.get("viewCount"))
                .or_else(|| map.get("playCount"))
                .or_else(|| map.get("impression_count"))
                .or_else(|| map.get("impressionCount"))
            {
                if let Some(num) = views.as_u64() {
                    return Some(num);
                } else if let Some(str_val) = views.as_str() {
                    if let Ok(num) = str_val.parse::<u64>() {
                        return Some(num);
                    }
                }
            }

            // Рекурсивно ищем в значениях
            for value in map.values() {
                if let Some(views) = deep_search_view_count(value) {
                    return Some(views);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(views) = deep_search_view_count(item) {
                    return Some(views);
                }
            }
        }
        _ => {}
    }
    None
}

fn extract_post_info(data: &Value) -> HashMap<String, String> {
    let mut info = HashMap::new();

    // Ищем информацию о посте в различных структурах
    if let Value::Object(map) = data {
        // Ищем post_id: сначала pk (как в Python версии), потом id
        if !info.contains_key("post_id") {
            if let Some(pk) = map.get("pk") {
                if let Some(pk_str) = pk.as_str() {
                    info.insert("post_id".to_string(), pk_str.to_string());
                } else if let Some(pk_num) = pk.as_u64() {
                    info.insert("post_id".to_string(), pk_num.to_string());
                }
            }
        }
        if !info.contains_key("post_id") {
            if let Some(id) = map.get("id").and_then(|v| v.as_str()) {
                info.insert("post_id".to_string(), id.to_string());
            }
        }

        // Ищем описание
        if !info.contains_key("description") {
            if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                info.insert("description".to_string(), text.to_string());
            } else if let Some(caption) = map.get("caption").and_then(|v| v.as_str()) {
                info.insert("description".to_string(), caption.to_string());
            }
        }

        // Ищем автора
        if !info.contains_key("author") {
            if let Some(username) = map.get("username").and_then(|v| v.as_str()) {
                info.insert("author".to_string(), username.to_string());
            }
        }

        // Ищем автора в объекте user/author
        if !info.contains_key("author") {
            if let Some(author) = map.get("user").or_else(|| map.get("author")) {
                if let Some(username) = author
                    .get("username")
                    .or_else(|| author.get("uniqueId"))
                    .and_then(|v| v.as_str())
                {
                    info.insert("author".to_string(), username.to_string());
                }
            }
        }

        // Ищем аватар автора
        if !info.contains_key("author_avatar") {
            if let Some(author) = map.get("user").or_else(|| map.get("author")) {
                if let Some(avatar) = author
                    .get("profile_pic_url")
                    .or_else(|| author.get("profilePicUrl"))
                    .or_else(|| author.get("profile_picture"))
                    .and_then(|v| v.as_str())
                {
                    info.insert("author_avatar".to_string(), normalize_instagram_url(avatar));
                }
            }
        }

        // Ищем статистику
        if !info.contains_key("like_count") {
            if let Some(likes) = map
                .get("like_count")
                .or_else(|| map.get("likes_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats.get("like_count").or_else(|| stats.get("likes_count"))
                    })
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("like_count".to_string(), likes.to_string());
            }
        }

        if !info.contains_key("share_count") {
            if let Some(shares) = map
                .get("share_count")
                .or_else(|| map.get("shares_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("share_count")
                            .or_else(|| stats.get("shares_count"))
                    })
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("share_count".to_string(), shares.to_string());
            }
        }

        if !info.contains_key("view_count") {
            // Ищем просмотры в разных местах
            let views = map
                .get("view_count")
                .or_else(|| map.get("views_count"))
                .or_else(|| map.get("play_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("view_count")
                            .or_else(|| stats.get("views_count"))
                            .or_else(|| stats.get("play_count"))
                    })
                })
                .or_else(|| {
                    // Для текстовых постов просмотры могут быть в text_post_app_info.impression_count
                    map.get("text_post_app_info")
                        .and_then(|tpa| tpa.get("impression_count"))
                })
                .or_else(|| {
                    // Может быть в video_versions или других местах для видео
                    map.get("video_versions")
                        .and_then(|vv| vv.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|v| v.get("view_count"))
                })
                .and_then(|v| {
                    // Обрабатываем как u64, но также проверяем строки
                    if let Some(num) = v.as_u64() {
                        Some(num)
                    } else if let Some(str_val) = v.as_str() {
                        str_val.parse::<u64>().ok()
                    } else {
                        None
                    }
                });

            if let Some(views) = views {
                info.insert("view_count".to_string(), views.to_string());
            }
        }

        if !info.contains_key("reply_count") {
            if let Some(replies) = map
                .get("reply_count")
                .or_else(|| map.get("replies_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("reply_count")
                            .or_else(|| stats.get("replies_count"))
                    })
                })
                .or_else(|| {
                    // Для текстовых постов ответы в text_post_app_info.direct_reply_count
                    map.get("text_post_app_info")
                        .and_then(|tpa| tpa.get("direct_reply_count"))
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("reply_count".to_string(), replies.to_string());
            }
        }

        if !info.contains_key("comment_count") {
            if let Some(comments) = map
                .get("comment_count")
                .or_else(|| map.get("comments_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("comment_count")
                            .or_else(|| stats.get("comments_count"))
                    })
                })
                .or_else(|| {
                    // Для текстовых постов комментарии могут быть в text_post_app_info
                    map.get("text_post_app_info")
                        .and_then(|tpa| tpa.get("comment_count"))
                        .or_else(|| {
                            // Или может быть direct_reply_count используется как comment_count
                            map.get("text_post_app_info")
                                .and_then(|tpa| tpa.get("direct_reply_count"))
                        })
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("comment_count".to_string(), comments.to_string());
            }
        }

        // Ищем repost_count (репосты) - для Threads это в text_post_app_info
        if !info.contains_key("repost_count") {
            if let Some(reposts) = map
                .get("repost_count")
                .or_else(|| map.get("reposts_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("repost_count")
                            .or_else(|| stats.get("reposts_count"))
                    })
                })
                .or_else(|| {
                    // Для текстовых постов репосты в text_post_app_info.repost_count
                    map.get("text_post_app_info")
                        .and_then(|tpa| tpa.get("repost_count"))
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("repost_count".to_string(), reposts.to_string());
            }
        }

        // Ищем quote_count (цитаты) - также в text_post_app_info
        if !info.contains_key("quote_count") {
            if let Some(quotes) = map
                .get("quote_count")
                .or_else(|| map.get("quotes_count"))
                .or_else(|| {
                    map.get("stats").and_then(|stats| {
                        stats
                            .get("quote_count")
                            .or_else(|| stats.get("quotes_count"))
                    })
                })
                .or_else(|| {
                    // Для текстовых постов цитаты в text_post_app_info.quote_count
                    map.get("text_post_app_info")
                        .and_then(|tpa| tpa.get("quote_count"))
                })
                .and_then(|v| v.as_u64())
            {
                info.insert("quote_count".to_string(), quotes.to_string());
            }
        }

        // Ищем информацию о музыке
        if let Some(music) = map.get("music").or_else(|| map.get("audio")) {
            if let Some(music_obj) = music.as_object() {
                if !info.contains_key("music_url") {
                    if let Some(url) = music_obj
                        .get("play_url")
                        .or_else(|| music_obj.get("playUrl"))
                        .or_else(|| music_obj.get("url"))
                        .or_else(|| music_obj.get("stream_url"))
                        .and_then(|v| v.as_str())
                    {
                        info.insert("music_url".to_string(), normalize_instagram_url(url));
                    }
                }
                if !info.contains_key("music_title") {
                    if let Some(title) = music_obj
                        .get("title")
                        .or_else(|| music_obj.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        info.insert("music_title".to_string(), title.to_string());
                    }
                }
                if !info.contains_key("music_cover_url") {
                    if let Some(cover) = music_obj
                        .get("cover_url")
                        .or_else(|| music_obj.get("coverUrl"))
                        .or_else(|| music_obj.get("cover"))
                        .or_else(|| music_obj.get("cover_large"))
                        .and_then(|v| v.as_str())
                    {
                        info.insert(
                            "music_cover_url".to_string(),
                            normalize_instagram_url(cover),
                        );
                    }
                }
            }
        }

        // Рекурсивный поиск в вложенных структурах
        // НО: если мы уже нашли view_count, не перезаписываем его
        let has_view_count = info.contains_key("view_count");

        for value in map.values() {
            if value.is_object() {
                let nested = extract_post_info(value);
                for (k, v) in nested {
                    // Для view_count используем только если еще не нашли
                    if !info.contains_key(&k) || (k == "view_count" && !has_view_count) {
                        info.insert(k, v);
                    }
                }
            } else if value.is_array() {
                // Также ищем в массивах
                if let Value::Array(arr) = value {
                    for item in arr {
                        if item.is_object() || item.is_array() {
                            let nested = extract_post_info(item);
                            for (k, v) in nested {
                                // Для view_count используем только если еще не нашли
                                if !info.contains_key(&k) || (k == "view_count" && !has_view_count)
                                {
                                    info.insert(k, v);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Дополнительный поиск view_count во всей структуре, если еще не нашли
        if !info.contains_key("view_count") {
            if let Some(views) = deep_search_view_count(data) {
                info.insert("view_count".to_string(), views.to_string());
            }
        }
    } else if let Value::Array(arr) = data {
        // Обрабатываем массивы - рекурсивно ищем во всех элементах
        for item in arr {
            if item.is_object() || item.is_array() {
                let nested = extract_post_info(item);
                for (k, v) in nested {
                    if !info.contains_key(&k) {
                        info.insert(k, v);
                    }
                }
            }
        }
    }

    info
}

pub fn extract_post_metadata(html: &str, page_url: &str) -> Result<PostMetadata> {
    let json_scripts = extract_json_scripts(html);

    // Извлекаем code из URL для фильтрации основного поста
    let target_code = extract_code_from_url(page_url);

    let mut all_videos = Vec::new();
    let mut all_images = Vec::new();
    let mut post_info = HashMap::new();

    // Сначала извлекаем post_id из JSON для более точного поиска
    let mut target_post_id: Option<String> = None;
    for script_data in &json_scripts {
        let info = extract_post_info(script_data);
        if let Some(pk) = info.get("post_id") {
            target_post_id = Some(pk.clone());
            break;
        }
    }

    for script_data in &json_scripts {
        // Ищем медиа (видео и изображения) только из основного поста
        // Используем data.media.id для более точного поиска
        let (videos, images) =
            find_media_in_json_filtered(script_data, "", true, &target_code, &target_post_id);
        all_videos.extend(videos);
        all_images.extend(images);

        // Ищем информацию о посте
        let info = extract_post_info(script_data);
        for (k, v) in info {
            if !post_info.contains_key(&k) {
                post_info.insert(k, v);
            }
        }
    }

    // Удаляем дубликаты изображений и фильтруем ненужные
    // ВАЖНО: Используем полный URL с параметрами для дедупликации!
    // Строгая фильтрация: исключаем аватары, миниатюры и связанные посты
    let mut unique_images: std::collections::HashSet<String> = std::collections::HashSet::new();
    for image_url in all_images {
        let url_lower = image_url.to_lowercase();

        // Исключаем аватары
        if url_lower.contains("t51.2885-19") || url_lower.contains("profile_pic") {
            continue;
        }

        // Исключаем миниатюры
        lazy_static! {
            static ref THUMBNAIL_RE: Regex = Regex::new(r"_s\d+x\d+").unwrap();
        }
        if THUMBNAIL_RE.is_match(&url_lower) {
            continue;
        }

        // Используем полный URL с параметрами
        unique_images.insert(image_url);
    }
    // Берем все уникальные изображения (включая карусель)
    // Фильтрация по target_post_id уже выполнена в find_media_in_json_filtered
    let image_urls: Vec<String> = unique_images.into_iter().collect();

    // Удаляем дубликаты видео, оставляя версию с лучшим качеством
    // В threads_parser.py они группируют по base_url и выбирают версию с максимальным video_type
    // НЕ фильтруем превью из video_versions - они могут иметь тот же video_type
    // Вместо этого выбираем видео с максимальным video_type (103 > 102 > 101)
    let mut unique_videos: HashMap<String, VideoUrl> = HashMap::new();
    for video in all_videos {
        let url_lower = video.url.to_lowercase();
        // Пропускаем только явные миниатюры (не из video_versions)
        // Но НЕ фильтруем видео из video_versions, даже если они выглядят как превью
        // Потому что в video_versions все видео имеют одинаковый base URL, но разные параметры
        if (url_lower.contains("_s")
            || url_lower.contains("thumbnail")
            || url_lower.contains("preview"))
            && !url_lower.contains("o1/v/t2/f2/m")
            && !url_lower.contains("/v/t2/f2/m")
        {
            continue;
        }

        // Группируем по base_url (как в threads_parser.py)
        // Для video_versions все версии имеют одинаковый base_url, но разные video_type
        // Выбираем версию с максимальным video_type
        let base_url = video.url.split('?').next().unwrap_or(&video.url);
        if let Some(existing) = unique_videos.get(base_url) {
            // Выбираем видео с большим video_type (если есть), иначе по приоритету
            // video_type: 103 > 102 > 101 (чем больше, тем лучше)
            let should_replace = match (video.video_type, existing.video_type) {
                (Some(v_type), Some(e_type)) => v_type > e_type, // Больший video_type = лучше (103 > 102 > 101)
                (Some(_), None) => true, // Видео с video_type лучше, чем без
                (None, Some(_)) => false, // Существующее с video_type лучше
                (None, None) => video.priority > existing.priority, // Если оба без video_type, сравниваем по приоритету
            };
            if should_replace {
                unique_videos.insert(base_url.to_string(), video);
            }
        } else {
            unique_videos.insert(base_url.to_string(), video);
        }
    }

    let video_urls: Vec<VideoUrl> = unique_videos.into_values().collect();

    // Определяем тип поста: приоритет видео
    // Если есть video_versions - это видео, даже если есть изображения (превью)
    // Если нет видео, но есть изображения - это фото
    let media_type = if !video_urls.is_empty() {
        "video"
    } else if !image_urls.is_empty() {
        "photo"
    } else {
        return Err(anyhow!("Не найдено медиа в посте"));
    };

    // Для видео выбираем лучшее (максимальный video_type = лучшее качество)
    // В threads_parser.py используется: priority = 10 + video_type, и выбирается максимальный
    // video_type обычно: 101, 102, 103 - чем больше, тем лучше качество
    let best_video = if !video_urls.is_empty() {
        Some(
            video_urls
                .iter()
                .max_by(|a, b| {
                    // Сначала сравниваем по video_type (если есть)
                    match (a.video_type, b.video_type) {
                        (Some(a_type), Some(b_type)) => {
                            // Больший video_type = лучшее качество
                            match a_type.cmp(&b_type) {
                                std::cmp::Ordering::Equal => {
                                    // Если video_type равны, сравниваем по приоритету
                                    match a.priority.cmp(&b.priority) {
                                        std::cmp::Ordering::Equal => {
                                            // Если приоритеты равны, выбираем более длинный URL (больше параметров)
                                            a.url.len().cmp(&b.url.len())
                                        }
                                        other => other,
                                    }
                                }
                                other => other,
                            }
                        }
                        (Some(_), None) => std::cmp::Ordering::Greater, // a лучше (есть video_type)
                        (None, Some(_)) => std::cmp::Ordering::Less,    // b лучше (есть video_type)
                        (None, None) => {
                            // Если оба без video_type, сравниваем по приоритету
                            match a.priority.cmp(&b.priority) {
                                std::cmp::Ordering::Equal => {
                                    // Если приоритеты равны, выбираем более длинный URL
                                    a.url.len().cmp(&b.url.len())
                                }
                                other => other,
                            }
                        }
                    }
                })
                .ok_or_else(|| anyhow!("Не найдено видео"))?
                .clone(),
        )
    } else {
        None
    };

    // Извлекаем post_id: сначала из JSON, потом из URL
    let post_id = post_info
        .get("post_id")
        .cloned()
        .or_else(|| {
            // Пытаемся извлечь из URL: /reel/DLcgOuZqx4_ или /p/ABC123
            lazy_static! {
                static ref REEL_ID_RE: Regex = Regex::new(r"/reel/([^/?]+)").unwrap();
                static ref POST_ID_RE: Regex = Regex::new(r"/p/([^/?]+)").unwrap();
            }
            if let Some(caps) = REEL_ID_RE.captures(page_url) {
                if let Some(id) = caps.get(1) {
                    return Some(id.as_str().to_string());
                }
            }
            if let Some(caps) = POST_ID_RE.captures(page_url) {
                if let Some(id) = caps.get(1) {
                    return Some(id.as_str().to_string());
                }
            }
            None
        })
        .unwrap_or_else(|| "unknown".to_string());

    let author = post_info
        .get("author")
        .cloned()
        .unwrap_or_else(|| "unknown".to_string());
    let description = post_info.get("description").cloned().unwrap_or_default();

    // Извлекаем статистику
    let like_count = post_info
        .get("like_count")
        .and_then(|v| v.parse::<u64>().ok());
    let share_count = post_info
        .get("share_count")
        .and_then(|v| v.parse::<u64>().ok());
    let view_count = post_info
        .get("view_count")
        .and_then(|v| v.parse::<u64>().ok());
    let reply_count = post_info
        .get("reply_count")
        .and_then(|v| v.parse::<u64>().ok());
    let comment_count = post_info
        .get("comment_count")
        .and_then(|v| v.parse::<u64>().ok());
    let repost_count = post_info
        .get("repost_count")
        .and_then(|v| v.parse::<u64>().ok());
    let quote_count = post_info
        .get("quote_count")
        .and_then(|v| v.parse::<u64>().ok());

    // Извлекаем информацию о музыке
    let music_url = post_info.get("music_url").cloned();
    let music_title = post_info.get("music_title").cloned();
    let music_cover_url = post_info.get("music_cover_url").cloned();

    // Извлекаем аватар автора
    let author_avatar = post_info.get("author_avatar").cloned();

    Ok(PostMetadata {
        media_type: media_type.to_string(),
        page_url: page_url.to_string(),
        description,
        author,
        post_id,
        video_urls: if let Some(video) = best_video {
            vec![video]
        } else {
            vec![]
        },
        image_urls,
        music_url,
        music_title,
        music_cover_url,
        like_count,
        share_count,
        view_count,
        reply_count,
        comment_count,
        repost_count,
        quote_count,
        author_avatar,
    })
}

pub fn path_to_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn metadata_document(metadata: &PostMetadata, assets: Vec<String>) -> MetadataDocument {
    let music = metadata.music_url.as_ref().map(|url| MusicInfo {
        title: metadata.music_title.clone().unwrap_or_default(),
        url: url.clone(),
        cover_url: metadata.music_cover_url.clone(),
    });

    MetadataDocument {
        media_type: metadata.media_type.clone(),
        author: metadata.author.clone(),
        post_id: metadata.post_id.clone(),
        page_url: metadata.page_url.clone(),
        description: metadata.description.clone(),
        music,
        assets,
        downloaded_at: Utc::now().to_rfc3339(),
        like_count: metadata.like_count,
        share_count: metadata.share_count,
        view_count: metadata.view_count,
        reply_count: metadata.reply_count,
        comment_count: metadata.comment_count,
        repost_count: metadata.repost_count,
        quote_count: metadata.quote_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- normalize_instagram_url ---

    #[test]
    fn normalize_escaped_slashes() {
        let url = "https:\\/\\/cdninstagram.com\\/video.mp4";
        assert_eq!(
            normalize_instagram_url(url),
            "https://cdninstagram.com/video.mp4"
        );
    }

    #[test]
    fn normalize_unicode_escape() {
        // & = &
        let url = "https://example.com/path?a=1\\u0026b=2";
        assert_eq!(
            normalize_instagram_url(url),
            "https://example.com/path?a=1&b=2"
        );
    }

    #[test]
    fn normalize_double_percent_equals() {
        // %3D = %3D = =
        let url = "https://example.com/path?sig\\u00253Dabc";
        let result = normalize_instagram_url(url);
        assert!(result.contains("%3D") || result.contains("="));
    }

    #[test]
    fn normalize_plain_url_unchanged() {
        let url = "https://cdninstagram.com/v/video.mp4?efg=abc";
        assert_eq!(normalize_instagram_url(url), url);
    }

    #[test]
    fn normalize_empty_string() {
        assert_eq!(normalize_instagram_url(""), "");
    }

    // --- extract_json_scripts ---

    #[test]
    fn extract_json_scripts_empty_html() {
        let result = extract_json_scripts("<html><body></body></html>");
        assert!(result.is_empty());
    }

    #[test]
    fn extract_json_scripts_single_valid() {
        let html = r#"<script type="application/json">{"key":"value"}</script>"#;
        let result = extract_json_scripts(html);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].get("key").and_then(|v| v.as_str()), Some("value"));
    }

    #[test]
    fn extract_json_scripts_multiple() {
        let html = r#"
            <script type="application/json">{"a":1}</script>
            <p>text</p>
            <script type='application/json'>{"b":2}</script>
        "#;
        let result = extract_json_scripts(html);
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn extract_json_scripts_invalid_json_skipped() {
        let html = r#"<script type="application/json">not valid json</script>"#;
        let result = extract_json_scripts(html);
        assert!(result.is_empty());
    }

    #[test]
    fn extract_json_scripts_non_json_script_ignored() {
        let html = r#"<script type="text/javascript">var x = 1;</script>"#;
        let result = extract_json_scripts(html);
        assert!(result.is_empty());
    }
}
