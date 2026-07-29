use reqwest::StatusCode;
use thiserror::Error;

pub type AkiraResult<T> = Result<T, AkiraError>;

/// Errors produced by the Hyperkira/Akira API client.
#[derive(Debug, Error)]
pub enum AkiraError {
    #[error("Akira request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("invalid Akira base URL: {0}")]
    InvalidBaseUrl(String),

    #[error("Akira returned HTTP {status}: {body}")]
    Api { status: StatusCode, body: String },

    #[error("Akira response decode failed: {source} (body: {body})")]
    Decode {
        source: serde_json::Error,
        body: String,
    },
}
