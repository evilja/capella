//! Shared request/response types used by the complete service endpoint clients.
//!
//! The reverse-engineered services frequently add fields without notice and
//! several routes return HTML, text, JSON, or binary data depending on the
//! request.  These types deliberately keep endpoint payloads lossless while
//! still providing a checked, discoverable endpoint catalog.

use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{RequestBuilder, StatusCode, Url, header::CONTENT_TYPE, multipart};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// HTTP verbs used by documented Capella endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
        }
    }

    pub const fn is_safe(self) -> bool {
        matches!(self, Self::Get | Self::Head | Self::Options)
    }
}

impl From<HttpMethod> for reqwest::Method {
    fn from(value: HttpMethod) -> Self {
        match value {
            HttpMethod::Get => Self::GET,
            HttpMethod::Post => Self::POST,
            HttpMethod::Put => Self::PUT,
            HttpMethod::Patch => Self::PATCH,
            HttpMethod::Delete => Self::DELETE,
            HttpMethod::Head => Self::HEAD,
            HttpMethod::Options => Self::OPTIONS,
        }
    }
}

/// Authentication behavior attached to a catalog entry.
///
/// Not every variant applies to every service.  Callers normally leave the
/// endpoint default unchanged, but `EndpointOptions::auth` can override it for
/// deployments whose permissions differ from the documented production site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointAuth {
    None,
    Public,
    Token,
    Xsrf,
    OptionalSession,
    Session,
    Role,
    Gateway,
    OptionalUser,
    User,
    External,
}

/// Expected request representation from the production client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestEncoding {
    None,
    Query,
    Json,
    Form,
    Multipart,
    Binary,
    Dynamic,
}

/// Expected response representation. `Auto` follows the HTTP Content-Type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResponseHint {
    #[default]
    Auto,
    Json,
    Text,
    Binary,
    Stream,
}

/// One route in a service's complete documented endpoint catalog.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointSpec {
    /// Stable lookup key: `"METHOD /canonical/path/{parameter}"`.
    pub key: &'static str,
    pub method: HttpMethod,
    /// Canonical path, or an absolute URL for an external service.
    pub path: &'static str,
    pub auth: EndpointAuth,
    pub request: RequestEncoding,
    pub response: ResponseHint,
    /// Short purpose copied from the reverse-engineered route inventory.
    pub description: &'static str,
}

impl EndpointSpec {
    pub const fn new(
        key: &'static str,
        method: HttpMethod,
        path: &'static str,
        auth: EndpointAuth,
        request: RequestEncoding,
        response: ResponseHint,
        description: &'static str,
    ) -> Self {
        Self {
            key,
            method,
            path,
            auth,
            request,
            response,
            description,
        }
    }
}

/// A file part for a documented multipart endpoint.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadFile {
    pub field_name: String,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Standard Base64-encoded file bytes. Keeping this representation in the
    /// shared API makes the same request portable through Rust, Node, and C.
    pub data_base64: String,
}

/// Per-call values for a catalog endpoint.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EndpointOptions {
    /// Values substituted into `{name}` placeholders in the endpoint path.
    pub path_params: BTreeMap<String, String>,
    /// Query values. Arrays create repeated query parameters; null is omitted.
    pub query: BTreeMap<String, Value>,
    /// JSON body. Mutually exclusive with `form`, `files`, and `body_base64`.
    pub body: Option<Value>,
    /// URL-encoded or multipart text fields.
    pub form: BTreeMap<String, Value>,
    /// Multipart files. Presence of any file selects multipart encoding.
    pub files: Vec<UploadFile>,
    /// Raw request bytes encoded as standard Base64.
    pub body_base64: Option<String>,
    /// Content-Type for `body_base64` or an explicit deployment override.
    pub content_type: Option<String>,
    /// Additional non-cookie request headers.
    pub headers: BTreeMap<String, String>,
    /// Override the authentication mode in the endpoint catalog.
    pub auth: Option<EndpointAuth>,
    /// Relative or absolute Referer override, mainly for Anizm player routes.
    pub referer: Option<String>,
    /// Response parsing override.
    pub response: Option<ResponseHint>,
    /// Per-request timeout override in milliseconds. Must be non-zero.
    pub timeout_ms: Option<u64>,
    /// Non-success statuses that should be returned instead of raised.
    pub allow_status: Vec<u16>,
}

impl EndpointOptions {
    pub fn from_json(value: &str) -> Result<Self, EndpointError> {
        if value.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(value).map_err(|error| {
            EndpointError::InvalidInput(format!("invalid endpoint options JSON: {error}"))
        })
    }
}

/// Lossless, binding-friendly response body.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum EndpointBody {
    Empty,
    Json(Value),
    Text(String),
    Base64(String),
}

impl EndpointBody {
    pub fn compact_message(&self) -> String {
        let text = match self {
            Self::Empty => "empty response".to_owned(),
            Self::Json(value) => value.to_string(),
            Self::Text(value) => value.clone(),
            Self::Base64(value) => format!("binary response ({} Base64 characters)", value.len()),
        };
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(1_000)
            .collect()
    }
}

/// Response returned by the complete endpoint API.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointResponse {
    pub status: u16,
    pub url: String,
    /// Repeated headers are joined with `, `. `set-cookie` is intentionally
    /// omitted because clients manage credentials internally.
    pub headers: BTreeMap<String, String>,
    pub body: EndpointBody,
}

/// Errors shared by endpoint catalogs and generic request execution.
#[derive(Debug, Error)]
pub enum EndpointError {
    #[error("invalid endpoint request: {0}")]
    InvalidInput(String),

    #[error("endpoint HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("endpoint returned HTTP {status}: {message}")]
    Status { status: StatusCode, message: String },

    #[error("endpoint returned an invalid response: {0}")]
    InvalidResponse(String),
}

/// Whether two URLs have the same scheme, host, and effective port.
pub fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

/// Find an endpoint by stable key.
pub fn find_endpoint<'a>(catalog: &'a [EndpointSpec], key: &str) -> Option<&'a EndpointSpec> {
    catalog.iter().find(|endpoint| endpoint.key == key)
}

/// Expand path placeholders and resolve a path against a service base URL.
pub fn endpoint_url(
    base: &Url,
    template: &str,
    params: &BTreeMap<String, String>,
) -> Result<Url, EndpointError> {
    let mut expanded = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('}').ok_or_else(|| {
            EndpointError::InvalidInput(format!("unclosed path placeholder in `{template}`"))
        })?;
        let name = &after[..end];
        let value = params.get(name).ok_or_else(|| {
            EndpointError::InvalidInput(format!("endpoint path requires `{name}`"))
        })?;
        if value.is_empty() {
            return Err(EndpointError::InvalidInput(format!(
                "endpoint path parameter `{name}` cannot be empty"
            )));
        }
        expanded.push_str(&utf8_percent_encode(value, NON_ALPHANUMERIC).to_string());
        rest = &after[end + 1..];
    }
    expanded.push_str(rest);

    if expanded.starts_with("http://") || expanded.starts_with("https://") {
        Url::parse(&expanded)
            .map_err(|error| EndpointError::InvalidInput(format!("invalid endpoint URL: {error}")))
    } else {
        base.join(expanded.trim_start_matches('/'))
            .map_err(|error| EndpointError::InvalidInput(format!("invalid endpoint path: {error}")))
    }
}

/// Apply caller query, headers, and one request body representation.
pub fn apply_endpoint_options(
    mut request: RequestBuilder,
    options: &EndpointOptions,
) -> Result<RequestBuilder, EndpointError> {
    if options.timeout_ms == Some(0) {
        return Err(EndpointError::InvalidInput(
            "timeoutMs must be greater than zero".to_owned(),
        ));
    }
    if let Some(timeout_ms) = options.timeout_ms {
        request = request.timeout(std::time::Duration::from_millis(timeout_ms));
    }

    let body_kinds = usize::from(options.body.is_some())
        + usize::from(!options.form.is_empty() || !options.files.is_empty())
        + usize::from(options.body_base64.is_some());
    if body_kinds > 1 {
        return Err(EndpointError::InvalidInput(
            "body, form/files, and bodyBase64 are mutually exclusive".to_owned(),
        ));
    }

    let query = value_pairs(&options.query)?;
    if !query.is_empty() {
        request = request.query(&query);
    }

    for (name, value) in &options.headers {
        if name.eq_ignore_ascii_case("cookie")
            || name.eq_ignore_ascii_case("authorization")
            || name.eq_ignore_ascii_case("gateway-token")
            || name.eq_ignore_ascii_case("x-csrf-token")
            || name.eq_ignore_ascii_case("x-xsrf-token")
        {
            return Err(EndpointError::InvalidInput(format!(
                "credential header `{name}` is managed by the service client"
            )));
        }
        request = request.header(name, value);
    }

    if !options.files.is_empty() {
        let mut form = multipart::Form::new();
        for (name, value) in value_pairs(&options.form)? {
            form = form.text(name, value);
        }
        for file in &options.files {
            if file.field_name.trim().is_empty() || file.file_name.trim().is_empty() {
                return Err(EndpointError::InvalidInput(
                    "multipart fieldName and fileName cannot be empty".to_owned(),
                ));
            }
            let bytes = STANDARD.decode(&file.data_base64).map_err(|error| {
                EndpointError::InvalidInput(format!(
                    "multipart file `{}` contains invalid Base64: {error}",
                    file.file_name
                ))
            })?;
            let mut part = multipart::Part::bytes(bytes).file_name(file.file_name.clone());
            if let Some(content_type) = &file.content_type {
                part = part.mime_str(content_type).map_err(|error| {
                    EndpointError::InvalidInput(format!(
                        "invalid multipart content type `{content_type}`: {error}"
                    ))
                })?;
            }
            form = form.part(file.field_name.clone(), part);
        }
        request = request.multipart(form);
    } else if !options.form.is_empty() {
        request = request.form(&value_pairs(&options.form)?);
    } else if let Some(body) = &options.body {
        request = request.json(body);
    } else if let Some(body) = &options.body_base64 {
        let bytes = STANDARD.decode(body).map_err(|error| {
            EndpointError::InvalidInput(format!("bodyBase64 is invalid: {error}"))
        })?;
        request = request.body(bytes);
    }

    if let Some(content_type) = &options.content_type {
        request = request.header(CONTENT_TYPE, content_type);
    }
    Ok(request)
}

/// Decode a complete response according to its Content-Type or explicit hint.
pub async fn decode_endpoint_response(
    response: reqwest::Response,
    hint: ResponseHint,
    allowed_statuses: &[u16],
) -> Result<EndpointResponse, EndpointError> {
    let status = response.status();
    let url = response.url().to_string();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut headers = BTreeMap::<String, String>::new();
    for (name, value) in response.headers() {
        if name.as_str().eq_ignore_ascii_case("set-cookie") {
            continue;
        }
        let Ok(value) = value.to_str() else {
            continue;
        };
        headers
            .entry(name.to_string())
            .and_modify(|current| {
                current.push_str(", ");
                current.push_str(value);
            })
            .or_insert_with(|| value.to_owned());
    }
    let bytes = response.bytes().await?;
    let body = if bytes.is_empty() {
        EndpointBody::Empty
    } else {
        let effective = match hint {
            ResponseHint::Auto | ResponseHint::Stream => {
                if content_type.starts_with("application/json") || content_type.contains("+json") {
                    ResponseHint::Json
                } else if content_type.starts_with("text/")
                    || content_type.contains("xml")
                    || content_type.contains("javascript")
                    || content_type.contains("x-www-form-urlencoded")
                {
                    ResponseHint::Text
                } else {
                    ResponseHint::Binary
                }
            }
            hint => hint,
        };
        match effective {
            ResponseHint::Json => {
                EndpointBody::Json(serde_json::from_slice(&bytes).map_err(|error| {
                    EndpointError::InvalidResponse(format!("invalid JSON: {error}"))
                })?)
            }
            ResponseHint::Text | ResponseHint::Stream => {
                EndpointBody::Text(String::from_utf8_lossy(&bytes).into_owned())
            }
            ResponseHint::Binary => EndpointBody::Base64(STANDARD.encode(&bytes)),
            ResponseHint::Auto => unreachable!("auto response hint was resolved"),
        }
    };
    if !status.is_success() && !allowed_statuses.contains(&status.as_u16()) {
        return Err(EndpointError::Status {
            status,
            message: body.compact_message(),
        });
    }
    Ok(EndpointResponse {
        status: status.as_u16(),
        url,
        headers,
        body,
    })
}

fn value_pairs(values: &BTreeMap<String, Value>) -> Result<Vec<(String, String)>, EndpointError> {
    let mut result = Vec::new();
    for (name, value) in values {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    result.push((name.clone(), scalar_string(item, name)?));
                }
            }
            value => result.push((name.clone(), scalar_string(value, name)?)),
        }
    }
    Ok(result)
}

fn scalar_string(value: &Value, name: &str) -> Result<String, EndpointError> {
    match value {
        Value::String(value) => Ok(value.clone()),
        Value::Bool(value) => Ok(value.to_string()),
        Value::Number(value) => Ok(value.to_string()),
        _ => Err(EndpointError::InvalidInput(format!(
            "query/form field `{name}` must contain a scalar or scalar array"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn expands_and_encodes_endpoint_placeholders() {
        let base = Url::parse("https://example.test/api/").unwrap();
        let params = BTreeMap::from([
            ("slug".to_owned(), "one/two".to_owned()),
            ("episode".to_owned(), "7".to_owned()),
        ]);
        let url =
            endpoint_url(&base, "/anime/{slug}/episode/{episode}?fansub=a b", &params).unwrap();
        assert_eq!(
            url.as_str(),
            "https://example.test/api/anime/one%2Ftwo/episode/7?fansub=a%20b"
        );
    }

    #[test]
    fn endpoint_options_accept_binding_json() {
        let options = EndpointOptions::from_json(
            r#"{"pathParams":{"id":"42"},"query":{"with":["a","b"]},"body":{"ok":true}}"#,
        )
        .unwrap();
        assert_eq!(options.path_params["id"], "42");
        assert_eq!(options.query["with"], json!(["a", "b"]));
        assert_eq!(options.body, Some(json!({ "ok": true })));
    }
}
