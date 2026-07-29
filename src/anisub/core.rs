use std::time::Duration;

use reqwest::{
    Client, StatusCode, Url,
    multipart::{Form, Part},
};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

const DEFAULT_BASE: &str = "https://anisub.co/";
pub const DEFAULT_FPS: &str = "23.976";

/// Errors produced by the AniSub client.
#[derive(Debug, Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("AniSub {operation} returned HTTP {status}: {message}")]
    Api {
        operation: &'static str,
        status: StatusCode,
        message: String,
    },

    #[error("AniSub returned an invalid response: {0}")]
    InvalidResponse(String),

    #[error("AniSub rejected the subtitle upload: {0}")]
    UploadRejected(String),

    #[error("invalid AniSub input: {0}")]
    InvalidInput(String),
}

/// Builder for [`AniSub`].
pub struct AniSubBuilder {
    api_key: String,
    base_url: Option<Url>,
}

impl AniSubBuilder {
    /// Override the AniSub origin. Primarily useful for integration tests.
    pub fn base_url(mut self, base_url: Url) -> Self {
        self.base_url = Some(base_url);
        self
    }

    pub fn build(self) -> Result<AniSub, Error> {
        if self.api_key.trim().is_empty() {
            return Err(Error::InvalidInput("API key cannot be empty".to_owned()));
        }
        let base_url = self
            .base_url
            .unwrap_or_else(|| Url::parse(DEFAULT_BASE).expect("valid AniSub URL"));
        if !matches!(base_url.scheme(), "http" | "https") || base_url.host_str().is_none() {
            return Err(Error::InvalidInput(
                "base URL must be an absolute HTTP(S) URL".to_owned(),
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("capella/", env!("CARGO_PKG_VERSION"), " anisub"))
            .build()?;
        Ok(AniSub {
            token: self.api_key,
            base_url,
            client,
        })
    }
}

/// Cloneable asynchronous client for AniSub search and subtitle upload.
#[derive(Clone)]
pub struct AniSub {
    token: String,
    base_url: Url,
    client: Client,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnimeMatch {
    /// AniSub's `media_id`, which identifies the corresponding AniList anime.
    pub media_id: i64,
    pub title_turkish: String,
    pub title_english: String,
    pub title_japanese: String,
    pub url_slug: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct UploadResult {
    pub subtitle_id: i64,
    pub filename: String,
}

impl AniSub {
    pub fn builder(api_key: impl Into<String>) -> AniSubBuilder {
        AniSubBuilder {
            api_key: api_key.into(),
            base_url: None,
        }
    }

    pub fn new(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::builder(api_key).build()
    }

    /// Search AniSub's public anime catalog by title.
    pub async fn search_anime(&self, query: &str) -> Result<Vec<AnimeMatch>, Error> {
        if query.trim().is_empty() {
            return Err(Error::InvalidInput(
                "search query cannot be empty".to_owned(),
            ));
        }
        let response = self
            .client
            .get(self.url("api/anime/search")?)
            .query(&[("q", query)])
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                operation: "anime search",
                status,
                message: compact(&text),
            });
        }
        let json: Value = serde_json::from_str(&text).map_err(|error| {
            Error::InvalidResponse(format!("search returned invalid JSON: {error}"))
        })?;
        let items = json.get("data").and_then(Value::as_array).ok_or_else(|| {
            Error::InvalidResponse("search response did not contain a `data` array".to_owned())
        })?;
        Ok(items.iter().filter_map(anime_match).collect())
    }

    /// Resolve by title, preferring an exact case-insensitive title match and
    /// otherwise returning the first AniSub search result.
    pub async fn resolve_anilist(&self, name: &str) -> Result<Option<AnimeMatch>, Error> {
        let results = self.search_anime(name).await?;
        let target = normalize_title(name);
        Ok(results
            .iter()
            .find(|item| {
                normalize_title(&item.title_english) == target
                    || normalize_title(&item.title_turkish) == target
                    || normalize_title(&item.title_japanese) == target
            })
            .cloned()
            .or_else(|| results.into_iter().next()))
    }

    /// Upload a ZIP containing an ASS subtitle using Pandora's exercised
    /// AniSub multipart contract.
    #[allow(clippy::too_many_arguments)]
    pub async fn upload_subtitle(
        &self,
        zip_bytes: Vec<u8>,
        zip_filename: &str,
        anilist_id: i64,
        release_name: &str,
        episode: u32,
        translator: &str,
        fps: &str,
    ) -> Result<UploadResult, Error> {
        validate_upload(
            &zip_bytes,
            zip_filename,
            anilist_id,
            release_name,
            translator,
            fps,
        )?;
        let part = Part::bytes(zip_bytes)
            .file_name(zip_filename.to_owned())
            .mime_str("application/zip")?;
        let form = Form::new()
            .part("subtitle_file", part)
            .text("subtitle_anilist_id", anilist_id.to_string())
            .text("subtitle_release_name", release_name.to_owned())
            .text("subtitle_language", "Türkçe")
            .text("subtitle_type", "Çeviri")
            .text("content_type", format!("Bölüm: {episode:02}"))
            .text("fps", fps.to_owned())
            .text("format", "ass")
            .text("subtitle_translator", translator.to_owned())
            .text("visibility", "public");
        let response = self
            .client
            .post(self.url("api/admin/subtitle/upload")?)
            .bearer_auth(&self.token)
            .multipart(form)
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                operation: "subtitle upload",
                status,
                message: compact(&text),
            });
        }
        let json: Value = serde_json::from_str(&text).map_err(|error| {
            Error::InvalidResponse(format!("upload returned invalid JSON: {error}"))
        })?;
        if !json
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let message = json
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(Error::UploadRejected(message.to_owned()));
        }
        let data = json.get("data").ok_or_else(|| {
            Error::InvalidResponse("upload response did not contain `data`".to_owned())
        })?;
        let subtitle_id = data
            .get("subtitle_id")
            .and_then(value_i64)
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                Error::InvalidResponse(
                    "upload response did not contain a positive `subtitle_id`".to_owned(),
                )
            })?;
        let filename = data
            .get("filename")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                Error::InvalidResponse("upload response did not contain `filename`".to_owned())
            })?;
        Ok(UploadResult {
            subtitle_id,
            filename: filename.to_owned(),
        })
    }

    fn url(&self, path: &str) -> Result<Url, Error> {
        self.base_url
            .join(path)
            .map_err(|error| Error::InvalidInput(format!("invalid API path: {error}")))
    }
}

fn anime_match(item: &Value) -> Option<AnimeMatch> {
    let media_id = item
        .get("media_id")
        .and_then(value_i64)
        .filter(|id| *id > 0)?;
    Some(AnimeMatch {
        media_id,
        title_turkish: string_field(item, "title_turkish"),
        title_english: string_field(item, "title_english"),
        title_japanese: string_field(item, "title_japanese"),
        url_slug: string_field(item, "url_slug"),
    })
}

fn string_field(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .or_else(|| value.as_str().and_then(|number| number.parse().ok()))
}

fn normalize_title(value: &str) -> String {
    value.trim().to_lowercase()
}

fn validate_upload(
    zip_bytes: &[u8],
    zip_filename: &str,
    anilist_id: i64,
    release_name: &str,
    translator: &str,
    fps: &str,
) -> Result<(), Error> {
    if zip_bytes.is_empty() {
        return Err(Error::InvalidInput(
            "subtitle ZIP cannot be empty".to_owned(),
        ));
    }
    for (value, name) in [
        (zip_filename, "ZIP filename"),
        (release_name, "release name"),
        (translator, "translator"),
        (fps, "FPS"),
    ] {
        if value.trim().is_empty() {
            return Err(Error::InvalidInput(format!("{name} cannot be empty")));
        }
    }
    if anilist_id <= 0 {
        return Err(Error::InvalidInput(
            "AniList ID must be greater than zero".to_owned(),
        ));
    }
    Ok(())
}

fn compact(value: &str) -> String {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.is_empty() {
        "empty response".to_owned()
    } else {
        value.chars().take(1000).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_numeric_and_string_media_ids() {
        let numeric = anime_match(&json!({
            "media_id": 52991,
            "title_english": "Frieren: Beyond Journey's End",
            "url_slug": "frieren"
        }))
        .unwrap();
        let string = anime_match(&json!({ "media_id": "20" })).unwrap();
        assert_eq!(numeric.media_id, 52991);
        assert_eq!(numeric.url_slug, "frieren");
        assert_eq!(string.media_id, 20);
    }

    #[test]
    fn validates_upload_before_network_access() {
        assert!(matches!(
            validate_upload(&[], "episode.zip", 1, "Release", "Translator", DEFAULT_FPS),
            Err(Error::InvalidInput(_))
        ));
        assert!(matches!(
            validate_upload(&[1], "episode.zip", 0, "Release", "Translator", DEFAULT_FPS),
            Err(Error::InvalidInput(_))
        ));
    }
}
