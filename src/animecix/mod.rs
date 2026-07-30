//! Async client for AnimeciX's exercised integration API.
//!
//! The publishing routes use a personal bearer token together with an Express
//! session and double-submit XSRF token. Capella keeps that session in memory,
//! refreshes it once after an authentication rejection, and leaves persistent
//! session storage to the embedding application.

pub mod endpoints;

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

use reqwest::{
    Method, StatusCode, Url,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, REFERER},
};
use serde::Serialize;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::http::{
    EndpointAuth, EndpointBody, EndpointError, EndpointOptions, EndpointResponse, EndpointSpec,
    apply_endpoint_options, decode_endpoint_response, endpoint_url, find_endpoint, same_origin,
};

pub use endpoints::ENDPOINTS;

const DEFAULT_BASE: &str = "https://animecix.tv/";
const DEFAULT_GATEWAY: &str = "https://gw.animecix.tv/";
const BOOTSTRAP_PATH: &str = "secure/translators";
const LOGIN_PATH: &str = "secure/auth/login";

/// Events accepted by AnimeciX's live Socket.IO gateway.
pub const LIVE_CLIENT_EVENTS: &[&str] = &[
    "loginViaWeb",
    "joinLive",
    "switchTranslator",
    "liveMessage",
    "deleteLiveMessage",
    "pauseLiveChat",
    "resumeLiveChat",
    "banLiveUser",
    "unbanLiveUser",
    "setLiveCooldown",
    "pinLiveMessage",
    "unpinLiveMessage",
    "adminSeekLive",
    "leaveLive",
];

/// Events consumed from AnimeciX's live Socket.IO gateway.
pub const LIVE_SERVER_EVENTS: &[&str] = &[
    "login",
    "connect",
    "disconnect",
    "liveJoined",
    "liveVideoData",
    "liveViewerCount",
    "liveCountdown",
    "liveStarted",
    "liveEnded",
    "liveResync",
    "liveChatBatch",
    "liveChatPaused",
    "liveChatCooldown",
    "liveMessageDeleted",
    "liveMessagePinned",
    "liveMessageUnpinned",
    "liveUserPurged",
    "liveBanned",
    "liveError",
];

/// Errors produced by the AnimeciX client.
#[derive(Debug, Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("AnimeciX returned HTTP {status}: {message}")]
    Api { status: StatusCode, message: String },

    #[error("AnimeciX returned an invalid response: {0}")]
    InvalidResponse(String),

    #[error("AnimeciX login credentials are required for this operation")]
    CredentialsRequired,

    #[error("AnimeciX authentication failed: {0}")]
    Authentication(String),

    #[error("invalid AnimeciX input: {0}")]
    InvalidInput(String),

    #[error(transparent)]
    Endpoint(#[from] EndpointError),

    #[error("AnimeciX real-time connection failed: {0}")]
    Realtime(#[from] crate::realtime::Error),
}

/// TMDB media type accepted by AnimeciX's import route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaType {
    Series,
    Movies,
}

impl MediaType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Series => "series",
            Self::Movies => "movies",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "series" => Ok(Self::Series),
            "movies" => Ok(Self::Movies),
            _ => Err(Error::InvalidInput(
                "media type must be `series` or `movies`".to_owned(),
            )),
        }
    }
}

/// Search result used for exact MyAnimeList-ID resolution.
#[derive(Clone, Debug, Serialize)]
pub struct SearchHit {
    pub acix_id: i64,
    pub mal_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub name: String,
    /// Complete production object for fields Capella does not model.
    pub raw: Value,
}

/// One translator/fansub template.
#[derive(Clone, Debug, Serialize)]
pub struct TranslatorTemplate {
    pub id: i64,
    pub mongo_id: Option<String>,
    pub name: String,
    pub translator: String,
    pub translator_url: Option<String>,
    pub discord: Option<String>,
    pub is_general: Option<bool>,
    pub raw: Value,
}

impl TranslatorTemplate {
    pub fn display_name(&self) -> String {
        if self.translator.is_empty() || self.translator.eq_ignore_ascii_case(&self.name) {
            self.name.clone()
        } else {
            format!("{} — {}", self.name, self.translator)
        }
    }
}

/// JSON response from one AnimeciX mutation.
#[derive(Clone, Debug, Serialize)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
}

/// Result from TMDB import, including IDs found in variable response wrappers.
#[derive(Clone, Debug, Serialize)]
pub struct TmdbImportResult {
    pub status: u16,
    pub acix_id: Option<i64>,
    pub body: Value,
}

/// Optional web-helper title metadata accepted by video forms.
#[derive(Clone, Debug, Serialize)]
pub struct VideoTitle {
    pub name: String,
    pub poster: Option<String>,
}

/// Shared AnimeciX video payload used by mixed multishare and multiple upload.
#[derive(Clone, Debug)]
pub struct VideoPayload {
    pub name: Option<String>,
    pub extra: String,
    pub thumbnail: Option<String>,
    pub url: String,
    pub template: i64,
    pub title_id: i64,
    pub season_num: Option<i64>,
    pub episode_num: Option<i64>,
    pub quality: String,
    pub language: String,
    pub category: String,
    pub order: i64,
    pub machine_translate: bool,
    pub hardcode: bool,
    pub title: Option<VideoTitle>,
}

impl VideoPayload {
    pub fn new(
        extra: impl Into<String>,
        url: impl Into<String>,
        template: i64,
        title_id: i64,
        season_num: Option<i64>,
        episode_num: Option<i64>,
    ) -> Self {
        Self {
            name: None,
            extra: extra.into(),
            thumbnail: None,
            url: url.into(),
            template,
            title_id,
            season_num,
            episode_num,
            quality: "regular".to_owned(),
            language: "tr".to_owned(),
            category: "full".to_owned(),
            order: 0,
            machine_translate: false,
            hardcode: false,
            title: None,
        }
    }
}

/// Exportable session values for applications that persist their own cache.
#[derive(Clone, Serialize)]
pub struct SessionTokens {
    pub connect_sid: String,
    pub xsrf_token: String,
}

/// Builder for [`AnimeciXClient`].
pub struct AnimeciXClientBuilder {
    bearer_token: String,
    credentials: Option<Credentials>,
    session: Option<SessionTokens>,
    base_url: Option<Url>,
    gateway_url: Option<Url>,
    allow_empty_bearer: bool,
}

impl AnimeciXClientBuilder {
    pub fn credentials(mut self, email: impl Into<String>, password: impl Into<String>) -> Self {
        self.credentials = Some(Credentials {
            email: email.into(),
            password: password.into(),
        });
        self
    }

    pub fn session(
        mut self,
        connect_sid: impl Into<String>,
        xsrf_token: impl Into<String>,
    ) -> Self {
        self.session = Some(SessionTokens {
            connect_sid: connect_sid.into(),
            xsrf_token: xsrf_token.into(),
        });
        self
    }

    /// Override the origin. Primarily useful for an integration-test server.
    pub fn base_url(mut self, base_url: Url) -> Self {
        self.base_url = Some(base_url);
        self
    }

    /// Override the Socket.IO live gateway origin.
    pub fn gateway_url(mut self, gateway_url: Url) -> Self {
        self.gateway_url = Some(gateway_url);
        self
    }

    pub fn build(self) -> Result<AnimeciXClient, Error> {
        if self.bearer_token.trim().is_empty() && !self.allow_empty_bearer {
            return Err(Error::InvalidInput(
                "AnimeciX bearer token cannot be empty".to_owned(),
            ));
        }
        if let Some(credentials) = &self.credentials
            && (credentials.email.trim().is_empty() || credentials.password.is_empty())
        {
            return Err(Error::InvalidInput(
                "AnimeciX email and password must both be non-empty".to_owned(),
            ));
        }
        if let Some(session) = &self.session
            && (session.connect_sid.is_empty() || session.xsrf_token.is_empty())
        {
            return Err(Error::InvalidInput(
                "AnimeciX session and XSRF tokens must both be non-empty".to_owned(),
            ));
        }
        let base_url = self
            .base_url
            .unwrap_or_else(|| Url::parse(DEFAULT_BASE).expect("valid AnimeciX URL"));
        if !matches!(base_url.scheme(), "http" | "https") || base_url.host_str().is_none() {
            return Err(Error::InvalidInput(
                "AnimeciX base URL must be an absolute HTTP(S) URL".to_owned(),
            ));
        }
        let gateway_url = self
            .gateway_url
            .unwrap_or_else(|| Url::parse(DEFAULT_GATEWAY).expect("valid AnimeciX gateway URL"));
        if !matches!(gateway_url.scheme(), "http" | "https" | "ws" | "wss")
            || gateway_url.host_str().is_none()
        {
            return Err(Error::InvalidInput(
                "AnimeciX gateway URL must be an absolute HTTP(S) or WS(S) URL".to_owned(),
            ));
        }
        let http = reqwest::Client::builder()
            .use_native_tls()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("capella/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(AnimeciXClient {
            inner: Arc::new(Inner {
                http,
                base_url,
                gateway_url,
                bearer_token: self.bearer_token,
                credentials: self.credentials,
                session: Mutex::new(self.session),
            }),
        })
    }
}

/// Cloneable asynchronous AnimeciX integration client.
#[derive(Clone)]
pub struct AnimeciXClient {
    inner: Arc<Inner>,
}

impl AnimeciXClient {
    pub fn builder(bearer_token: impl Into<String>) -> AnimeciXClientBuilder {
        AnimeciXClientBuilder {
            bearer_token: bearer_token.into(),
            credentials: None,
            session: None,
            base_url: None,
            gateway_url: None,
            allow_empty_bearer: false,
        }
    }

    /// Construct a token client. Privileged operations additionally require a
    /// session supplied through the builder.
    pub fn new(bearer_token: impl Into<String>) -> Result<Self, Error> {
        Self::builder(bearer_token).build()
    }

    /// Construct an anonymous client for public `/api/v1` and web reads.
    pub fn anonymous() -> Result<Self, Error> {
        let mut builder = Self::builder("");
        builder.allow_empty_bearer = true;
        builder.build()
    }

    /// Construct a session client without a personal access token. This is
    /// sufficient for normal authenticated web/account routes; integrations
    /// that publish should prefer [`Self::with_credentials`].
    pub fn with_web_credentials(
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self, Error> {
        let mut builder = Self::builder("").credentials(email, password);
        builder.allow_empty_bearer = true;
        builder.build()
    }

    /// Construct a client that can create and refresh its web session.
    pub fn with_credentials(
        bearer_token: impl Into<String>,
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::builder(bearer_token)
            .credentials(email, password)
            .build()
    }

    /// Construct a client from caller-persisted session values.
    pub fn with_session(
        bearer_token: impl Into<String>,
        connect_sid: impl Into<String>,
        xsrf_token: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::builder(bearer_token)
            .session(connect_sid, xsrf_token)
            .build()
    }

    /// Log in now instead of waiting for the first authenticated request.
    pub async fn authenticate(&self) -> Result<(), Error> {
        self.ensure_session().await.map(|_| ())
    }

    /// Return the current in-memory session, logging in first when necessary.
    /// Treat these values as credentials and persist them only in protected
    /// storage.
    pub async fn session_tokens(&self) -> Result<SessionTokens, Error> {
        self.ensure_session().await
    }

    /// Every HTTP route documented in `ACIX_API.md`.
    pub const fn endpoint_catalog() -> &'static [EndpointSpec] {
        ENDPOINTS
    }

    /// Execute one route from [`Self::endpoint_catalog`].
    ///
    /// Endpoint keys have the exact form `METHOD /path/{parameter}`. Path
    /// placeholders, query values, JSON/form/multipart bodies, and response
    /// overrides are supplied through [`EndpointOptions`]. Authentication is
    /// selected by the catalog and can be overridden for deployment-specific
    /// permission changes.
    pub async fn request_endpoint(
        &self,
        key: &str,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let endpoint = find_endpoint(ENDPOINTS, key).ok_or_else(|| {
            EndpointError::InvalidInput(format!("unknown AnimeciX endpoint `{key}`"))
        })?;
        self.execute_endpoint(endpoint, options).await
    }

    /// Connect and authenticate the AnimeciX live Socket.IO gateway. All
    /// documented moderation/control events can be sent with
    /// [`crate::realtime::Connection::emit`].
    pub async fn live_gateway(&self) -> Result<crate::realtime::Connection, Error> {
        let response = self
            .request_endpoint("GET /secure/gw-token", &EndpointOptions::default())
            .await?;
        let token = live_gateway_token(&response.body).ok_or_else(|| {
            Error::InvalidResponse("gateway-token response did not contain a token".to_owned())
        })?;
        let headers = BTreeMap::from([
            ("Origin".to_owned(), origin(&self.inner.base_url)),
            ("Referer".to_owned(), self.inner.base_url.to_string()),
        ]);
        let connection =
            crate::realtime::Connection::socket_io(self.inner.gateway_url.as_str(), &headers)
                .await?;
        connection
            .emit("loginViaWeb", &[Value::String(token)])
            .await?;
        Ok(connection)
    }

    /// Connect, authenticate, wait for the gateway login event, and join one
    /// live event/translator room.
    pub async fn join_live(
        &self,
        event_id: Value,
        translator_id: Value,
    ) -> Result<crate::realtime::Connection, Error> {
        let connection = self.live_gateway().await?;
        loop {
            let event = connection
                .next_timeout(Duration::from_secs(20))
                .await
                .ok_or_else(|| Error::Authentication("live gateway login timed out".to_owned()))?;
            match event.event.as_deref() {
                Some("login") | Some("connect") => break,
                Some("liveError") | Some("error") => {
                    return Err(Error::Authentication(format!(
                        "live gateway rejected login: {}",
                        event.data
                    )));
                }
                _ => {}
            }
        }
        connection
            .emit("joinLive", &[event_id, translator_id])
            .await?;
        Ok(connection)
    }

    /// Search through the public/personal-token API.
    pub async fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, Error> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        if limit == 0 {
            return Err(Error::InvalidInput(
                "search limit must be greater than zero".to_owned(),
            ));
        }
        let mut url = self.url("api/v1/search")?;
        url.path_segments_mut()
            .map_err(|_| Error::InvalidInput("AnimeciX URL cannot be a base".to_owned()))?
            .push(query);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
        let (_, value) = self.token_json(Method::GET, url).await?;
        Ok(result_array(&value)
            .into_iter()
            .filter_map(search_hit)
            .collect())
    }

    /// Resolve a search result only when its MAL ID exactly matches.
    pub async fn resolve_mal_id(
        &self,
        query: &str,
        mal_id: i64,
    ) -> Result<Option<SearchHit>, Error> {
        if mal_id <= 0 {
            return Err(Error::InvalidInput(
                "MAL ID must be greater than zero".to_owned(),
            ));
        }
        Ok(self
            .search(query, 20)
            .await?
            .into_iter()
            .find(|hit| hit.mal_id == Some(mal_id)))
    }

    /// List translator templates through the public/personal-token API.
    pub async fn translators(&self) -> Result<Vec<TranslatorTemplate>, Error> {
        let url = self.url("api/v1/translators")?;
        let (_, value) = self.token_json(Method::GET, url).await?;
        let mut templates = result_array(&value)
            .into_iter()
            .filter_map(translator_template)
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        templates.retain(|template| seen.insert(template.id));
        templates.sort_by(|left, right| {
            left.display_name()
                .to_lowercase()
                .cmp(&right.display_name().to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(templates)
    }

    /// Import/resolve a TMDB title through the personal API.
    pub async fn import_tmdb(
        &self,
        tmdb_id: &str,
        media_type: MediaType,
    ) -> Result<TmdbImportResult, Error> {
        validate_nonempty(tmdb_id, "TMDB ID")?;
        if !tmdb_id.chars().all(|character| character.is_ascii_digit()) {
            return Err(Error::InvalidInput(
                "TMDB ID must contain only decimal digits".to_owned(),
            ));
        }
        let url = self.url("api/v1/media/import")?;
        let (status, body) = self
            .authenticated_json(
                Method::POST,
                url,
                Some(json!({
                    "tmdbId": tmdb_id,
                    "mediaType": media_type.as_str(),
                })),
            )
            .await?;
        Ok(TmdbImportResult {
            status: status.as_u16(),
            acix_id: extract_id(&body),
            body,
        })
    }

    /// Queue one source through mixed multishare.
    pub async fn publish_multishare(&self, payload: &VideoPayload) -> Result<ApiResponse, Error> {
        validate_video_payload(payload)?;
        let body = video_payload(payload, "multishare", &payload.url);
        let (status, body) = self
            .authenticated_json(
                Method::POST,
                self.url("secure/multishare/mixed")?,
                Some(body),
            )
            .await?;
        Ok(ApiResponse {
            status: status.as_u16(),
            body,
        })
    }

    /// Publish one or more unique links through AnimeciX's “Toplu Ekle” flow.
    pub async fn publish_multiple(
        &self,
        payload: &VideoPayload,
        links: &[String],
    ) -> Result<ApiResponse, Error> {
        validate_video_payload(payload)?;
        let links = unique_links(links)?;
        let body = video_payload(payload, "multiple", &links.join("\n"));
        let (status, body) = self
            .authenticated_json(
                Method::POST,
                self.url("secure/videos/multiple")?,
                Some(body),
            )
            .await?;
        Ok(ApiResponse {
            status: status.as_u16(),
            body,
        })
    }

    async fn execute_endpoint(
        &self,
        endpoint: &EndpointSpec,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let auth = options.auth.unwrap_or(endpoint.auth);
        if matches!(
            auth,
            EndpointAuth::Gateway | EndpointAuth::OptionalUser | EndpointAuth::User
        ) {
            return Err(EndpointError::InvalidInput(format!(
                "authentication mode {auth:?} does not apply to AnimeciX"
            ))
            .into());
        }
        let url = endpoint_url(&self.inner.base_url, endpoint.path, &options.path_params)?;
        if !same_origin(&url, &self.inner.base_url)
            && matches!(
                auth,
                EndpointAuth::Token
                    | EndpointAuth::Xsrf
                    | EndpointAuth::OptionalSession
                    | EndpointAuth::Session
                    | EndpointAuth::Role
            )
        {
            return Err(EndpointError::InvalidInput(
                "AnimeciX credentials cannot be sent to a cross-origin endpoint".to_owned(),
            )
            .into());
        }
        let attempts = if matches!(auth, EndpointAuth::Session | EndpointAuth::Role)
            && !is_legacy_get_mutation(endpoint.path, endpoint.method)
        {
            2
        } else {
            1
        };
        for attempt in 0..attempts {
            let session = match auth {
                EndpointAuth::Session | EndpointAuth::Role => Some(self.ensure_session().await?),
                EndpointAuth::OptionalSession => self.inner.session.lock().await.clone(),
                _ => None,
            };
            let xsrf = if auth == EndpointAuth::Xsrf {
                Some(self.bootstrap_xsrf().await?)
            } else {
                None
            };

            let mut request = self
                .inner
                .http
                .request(endpoint.method.into(), url.clone())
                .header(ACCEPT, "application/json, text/plain, text/html, */*");
            if matches!(
                auth,
                EndpointAuth::Token | EndpointAuth::Session | EndpointAuth::Role
            ) && !self.inner.bearer_token.is_empty()
            {
                request =
                    request.header(AUTHORIZATION, format!("Bearer {}", self.inner.bearer_token));
            }
            if let Some(session) = &session {
                request = request.header(COOKIE, cookie_header(session));
                if !endpoint.method.is_safe() {
                    request = request.header("X-XSRF-TOKEN", percent_decode(&session.xsrf_token));
                }
            } else if let Some(xsrf) = &xsrf {
                request = request
                    .header(COOKIE, format!("XSRF-TOKEN={xsrf}"))
                    .header("X-XSRF-TOKEN", percent_decode(xsrf));
            }
            if !endpoint.method.is_safe() {
                request = request.header(ORIGIN, origin(&self.inner.base_url)).header(
                    REFERER,
                    options
                        .referer
                        .as_deref()
                        .unwrap_or(self.inner.base_url.as_str()),
                );
            }
            request = apply_endpoint_options(request, options)?;
            let response = request.send().await?;
            let status = response.status();
            let response_xsrf = response
                .cookies()
                .find(|cookie| cookie.name() == "XSRF-TOKEN")
                .map(|cookie| cookie.value().to_owned())
                .or_else(|| xsrf.clone());
            let response_sid = response
                .cookies()
                .find(|cookie| cookie.name() == "connect.sid")
                .map(|cookie| cookie.value().to_owned());

            let rejected_session = matches!(auth, EndpointAuth::Session | EndpointAuth::Role)
                && matches!(status.as_u16(), 401 | 403 | 419);
            if rejected_session {
                if let Some(session) = &session {
                    self.clear_session(session).await;
                }
                if attempt + 1 < attempts {
                    continue;
                }
            }

            if !rejected_session {
                if let Some(current) = session {
                    if let Some(xsrf_token) = response_xsrf {
                        let mut stored = self.inner.session.lock().await;
                        if stored
                            .as_ref()
                            .is_some_and(|value| value.connect_sid == current.connect_sid)
                        {
                            *stored = Some(SessionTokens {
                                connect_sid: current.connect_sid,
                                xsrf_token,
                            });
                        }
                    }
                } else if let (Some(connect_sid), Some(xsrf_token)) = (response_sid, response_xsrf)
                {
                    *self.inner.session.lock().await = Some(SessionTokens {
                        connect_sid,
                        xsrf_token,
                    });
                }
            }

            let mut allowed = options.allow_status.clone();
            if status.is_redirection() {
                allowed.push(status.as_u16());
            }
            let decoded = decode_endpoint_response(
                response,
                options.response.unwrap_or(endpoint.response),
                &allowed,
            )
            .await?;
            if same_origin(&url, &self.inner.base_url)
                && decoded
                    .headers
                    .get("content-type")
                    .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/html"))
            {
                return Err(Error::InvalidResponse(
                    "API route returned SPA/HTML content".to_owned(),
                ));
            }
            return Ok(decoded);
        }
        unreachable!("AnimeciX endpoint retry loop always returns")
    }

    async fn ensure_session(&self) -> Result<SessionTokens, Error> {
        let mut session = self.inner.session.lock().await;
        if let Some(session) = session.as_ref() {
            return Ok(session.clone());
        }
        let created = self.bootstrap_session().await?;
        *session = Some(created.clone());
        Ok(created)
    }

    async fn bootstrap_session(&self) -> Result<SessionTokens, Error> {
        let credentials = self
            .inner
            .credentials
            .as_ref()
            .ok_or(Error::CredentialsRequired)?;
        let mut xsrf_token = self.bootstrap_xsrf().await?;
        let response = self
            .inner
            .http
            .post(self.url(LOGIN_PATH)?)
            .header(COOKIE, format!("XSRF-TOKEN={xsrf_token}"))
            .header("X-XSRF-TOKEN", percent_decode(&xsrf_token))
            .header(ACCEPT, "application/json, text/plain, */*")
            .header(CONTENT_TYPE, "application/json")
            .header(ORIGIN, origin(&self.inner.base_url))
            .header(REFERER, self.url("login")?.as_str())
            .json(&json!({
                "email": credentials.email,
                "password": credentials.password,
                "remember": true,
            }))
            .send()
            .await?;
        let status = response.status();
        let mut connect_sid = String::new();
        for cookie in response.cookies() {
            match cookie.name() {
                "connect.sid" => connect_sid = cookie.value().to_owned(),
                "XSRF-TOKEN" => xsrf_token = cookie.value().to_owned(),
                _ => {}
            }
        }
        let body = response_value(response).await?;
        if !status.is_success() {
            return Err(Error::Authentication(format!(
                "login returned {status}: {}",
                compact_value(&body)
            )));
        }
        if connect_sid.is_empty() {
            return Err(Error::Authentication(format!(
                "login returned no connect.sid cookie (HTTP {status})"
            )));
        }
        Ok(SessionTokens {
            connect_sid,
            xsrf_token,
        })
    }

    async fn bootstrap_xsrf(&self) -> Result<String, Error> {
        let response = self
            .inner
            .http
            .get(self.url(BOOTSTRAP_PATH)?)
            .header(ACCEPT, "application/json, text/plain, */*")
            .send()
            .await?;
        let status = response.status();
        let xsrf_token = response
            .cookies()
            .find(|cookie| cookie.name() == "XSRF-TOKEN")
            .map(|cookie| cookie.value().to_owned())
            .unwrap_or_default();
        if !status.is_success() || xsrf_token.is_empty() {
            return Err(Error::Authentication(format!(
                "XSRF bootstrap returned {status} (token present: {})",
                !xsrf_token.is_empty()
            )));
        }
        Ok(xsrf_token)
    }

    async fn clear_session(&self, rejected: &SessionTokens) {
        let mut session = self.inner.session.lock().await;
        if session
            .as_ref()
            .is_some_and(|current| current.connect_sid == rejected.connect_sid)
        {
            *session = None;
        }
    }

    async fn token_json(&self, method: Method, url: Url) -> Result<(StatusCode, Value), Error> {
        let response = self
            .inner
            .http
            .request(method, url)
            .header(AUTHORIZATION, format!("Bearer {}", self.inner.bearer_token))
            .header(ACCEPT, "application/json, text/plain, */*")
            .send()
            .await?;
        let status = response.status();
        let value = response_value(response).await?;
        if !status.is_success() {
            return Err(Error::Api {
                status,
                message: compact_value(&value),
            });
        }
        Ok((status, value))
    }

    async fn authenticated_json(
        &self,
        method: Method,
        url: Url,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), Error> {
        for attempt in 0..2 {
            let session = self.ensure_session().await?;
            let mut request = self
                .inner
                .http
                .request(method.clone(), url.clone())
                .header(AUTHORIZATION, format!("Bearer {}", self.inner.bearer_token))
                .header(COOKIE, cookie_header(&session))
                .header(ACCEPT, "application/json, text/plain, */*");
            if !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) {
                request = request
                    .header("X-XSRF-TOKEN", percent_decode(&session.xsrf_token))
                    .header(ORIGIN, origin(&self.inner.base_url))
                    .header(REFERER, self.inner.base_url.as_str());
            }
            if let Some(body) = &body {
                request = request.json(body);
            }
            let response = request.send().await?;
            let status = response.status();
            let value = response_value(response).await?;
            if attempt == 0 && matches!(status.as_u16(), 401 | 403 | 419) {
                self.clear_session(&session).await;
                continue;
            }
            if !status.is_success() {
                return Err(Error::Api {
                    status,
                    message: compact_value(&value),
                });
            }
            return Ok((status, value));
        }
        unreachable!("authenticated request retry loop always returns")
    }

    fn url(&self, path: &str) -> Result<Url, Error> {
        self.inner
            .base_url
            .join(path)
            .map_err(|error| Error::InvalidInput(format!("invalid AnimeciX path: {error}")))
    }
}

struct Inner {
    http: reqwest::Client,
    base_url: Url,
    gateway_url: Url,
    bearer_token: String,
    credentials: Option<Credentials>,
    session: Mutex<Option<SessionTokens>>,
}

struct Credentials {
    email: String,
    password: String,
}

async fn response_value(response: reqwest::Response) -> Result<Value, Error> {
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = response.bytes().await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    if content_type.starts_with("text/html") {
        return Err(Error::InvalidResponse(
            "API route returned SPA/HTML content".to_owned(),
        ));
    }
    if content_type.starts_with("application/json") || content_type.contains("+json") {
        return serde_json::from_slice(&bytes)
            .map_err(|error| Error::InvalidResponse(format!("invalid JSON: {error}")));
    }
    Ok(Value::String(
        String::from_utf8_lossy(&bytes).trim().to_owned(),
    ))
}

fn is_legacy_get_mutation(path: &str, method: crate::http::HttpMethod) -> bool {
    method == crate::http::HttpMethod::Get
        && (path.ends_with("/delete")
            || path.ends_with("/like")
            || path.ends_with("/dislike")
            || path.ends_with("/unlike")
            || path.ends_with("/undislike")
            || path.starts_with("/secure/delete_episode_report/")
            || path == "/secure/history/delete-all-titles"
            || path.starts_with("/secure/multishare/move")
            || path.starts_with("/secure/multishare/remove")
            || path.starts_with("/secure/update-episode-release-date/")
            || path.starts_with("/secure/users/set-best-anime/"))
}

fn live_gateway_token(body: &EndpointBody) -> Option<String> {
    match body {
        EndpointBody::Text(value) => (!value.trim().is_empty()).then(|| value.trim().to_owned()),
        EndpointBody::Json(Value::String(value)) => {
            (!value.trim().is_empty()).then(|| value.trim().to_owned())
        }
        EndpointBody::Json(value) => ["token", "gwToken", "gatewayToken"]
            .iter()
            .find_map(|key| value.get(*key).and_then(Value::as_str))
            .or_else(|| value.get("data").and_then(Value::as_str))
            .or_else(|| {
                value.get("data").and_then(|data| {
                    ["token", "gwToken", "gatewayToken"]
                        .iter()
                        .find_map(|key| data.get(*key).and_then(Value::as_str))
                })
            })
            .map(str::to_owned),
        _ => None,
    }
}

fn cookie_header(session: &SessionTokens) -> String {
    format!(
        "connect.sid={}; theme=Dark; null_cookie_notice=1; XSRF-TOKEN={}",
        session.connect_sid, session.xsrf_token
    )
}

fn origin(url: &Url) -> String {
    let mut origin = format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    origin
}

fn search_hit(value: Value) -> Option<SearchHit> {
    let acix_id = value.get("id").and_then(value_i64)?;
    Some(SearchHit {
        acix_id,
        mal_id: value.get("mal_id").and_then(value_i64),
        tmdb_id: value.get("tmdb_id").and_then(value_i64),
        name: pick_name(&value),
        raw: value,
    })
}

fn translator_template(value: Value) -> Option<TranslatorTemplate> {
    let id = value.get("id").and_then(value_i64).filter(|id| *id > 0)?;
    let translator = string_field(&value, "translator").unwrap_or_default();
    let name = string_field(&value, "name")
        .or_else(|| (!translator.is_empty()).then(|| translator.clone()))?;
    Some(TranslatorTemplate {
        id,
        mongo_id: string_field(&value, "_id"),
        name,
        translator,
        translator_url: string_field(&value, "translator_url"),
        discord: string_field(&value, "discord"),
        is_general: value.get("is_general").and_then(Value::as_bool),
        raw: value,
    })
}

fn result_array(value: &Value) -> Vec<Value> {
    if let Some(items) = value.as_array() {
        return items.clone();
    }
    ["results", "data", "animes", "titles", "hits"]
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn pick_name(value: &Value) -> String {
    [
        "name",
        "title",
        "original_title",
        "title_tr",
        "title_en",
        "original_name",
    ]
    .iter()
    .find_map(|key| string_field(value, key))
    .unwrap_or_default()
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .or_else(|| value.as_str().and_then(|number| number.parse().ok()))
}

fn extract_id(value: &Value) -> Option<i64> {
    for key in ["id", "title_id", "media_id", "acix_id"] {
        if let Some(id) = value.get(key).and_then(value_i64) {
            return Some(id);
        }
    }
    for parent in ["data", "media", "title", "result", "mediaItem"] {
        if let Some(value) = value.get(parent) {
            for key in ["id", "title_id", "media_id", "acix_id"] {
                if let Some(id) = value.get(key).and_then(value_i64) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn video_payload(payload: &VideoPayload, upload_type: &str, url: &str) -> Value {
    json!({
        "name": payload.name,
        "extra": payload.extra,
        "thumbnail": payload.thumbnail,
        "url": url,
        "quality": payload.quality,
        "type": upload_type,
        "template": payload.template,
        "category": payload.category,
        "title_id": payload.title_id,
        "season_num": payload.season_num,
        "episode_num": payload.episode_num,
        "language": payload.language,
        "order": payload.order,
        "machine_translate": payload.machine_translate,
        "hardcode": payload.hardcode,
        "title": payload.title,
    })
}

fn unique_links(links: &[String]) -> Result<Vec<String>, Error> {
    let mut seen = HashSet::new();
    let links = links
        .iter()
        .map(|link| link.trim())
        .filter(|link| !link.is_empty())
        .filter(|link| seen.insert((*link).to_owned()))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if links.is_empty() {
        Err(Error::InvalidInput(
            "multiple publishing requires at least one URL".to_owned(),
        ))
    } else {
        Ok(links)
    }
}

fn validate_video_payload(payload: &VideoPayload) -> Result<(), Error> {
    validate_nonempty(&payload.url, "video URL")?;
    validate_nonempty(&payload.quality, "quality")?;
    validate_nonempty(&payload.language, "language")?;
    validate_nonempty(&payload.category, "category")?;
    if payload.template < 0 {
        return Err(Error::InvalidInput(
            "translator template ID cannot be negative".to_owned(),
        ));
    }
    if payload.title_id <= 0 {
        return Err(Error::InvalidInput(
            "AnimeciX title ID must be greater than zero".to_owned(),
        ));
    }
    if payload.season_num.is_some_and(|number| number < 0)
        || payload.episode_num.is_some_and(|number| number < 0)
    {
        return Err(Error::InvalidInput(
            "season and episode numbers cannot be negative".to_owned(),
        ));
    }
    Ok(())
}

fn validate_nonempty(value: &str, name: &str) -> Result<(), Error> {
    if value.trim().is_empty() {
        Err(Error::InvalidInput(format!("{name} cannot be empty")))
    } else {
        Ok(())
    }
}

fn compact_value(value: &Value) -> String {
    let text = match value {
        Value::String(value) => value.clone(),
        value => value.to_string(),
    };
    text.chars().take(1000).collect()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            output.push((high << 4) | low);
            index += 3;
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(output).unwrap_or_else(|_| value.to_owned())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_endpoint_catalog_is_unique() {
        assert_eq!(ENDPOINTS.len(), 338);
        let keys = ENDPOINTS
            .iter()
            .map(|endpoint| endpoint.key)
            .collect::<HashSet<_>>();
        assert_eq!(keys.len(), ENDPOINTS.len());
        assert!(keys.contains("GET /api/v1/titles"));
        assert!(keys.contains("POST /secure/access-tokens"));
        assert!(keys.contains("GET https://gw.animecix.tv/rooms"));
    }

    #[test]
    fn exact_mal_search_parsing_preserves_raw() {
        let hit = search_hit(json!({
            "id": 123,
            "mal_id": "20",
            "tmdb_id": 46260,
            "name": "Naruto",
            "custom": true
        }))
        .unwrap();
        assert_eq!(hit.acix_id, 123);
        assert_eq!(hit.mal_id, Some(20));
        assert_eq!(hit.raw["custom"], true);
    }

    #[test]
    fn parses_sorts_and_labels_translators() {
        let mut templates = result_array(&json!([
            { "id": 218, "name": "SomeSub", "translator": "SomeSub" },
            { "id": 50, "name": "Akira Fansub", "translator": "AkiraSubs" }
        ]))
        .into_iter()
        .filter_map(translator_template)
        .collect::<Vec<_>>();
        templates.sort_by_key(TranslatorTemplate::display_name);
        assert_eq!(templates[0].display_name(), "Akira Fansub — AkiraSubs");
        assert_eq!(templates[1].display_name(), "SomeSub");
    }

    #[test]
    fn multiple_payload_deduplicates_newline_links() {
        let links = unique_links(&[
            "https://drive.example/video".to_owned(),
            " https://drive.example/video ".to_owned(),
            "https://voe.example/video".to_owned(),
        ])
        .unwrap();
        assert_eq!(
            links.join("\n"),
            "https://drive.example/video\nhttps://voe.example/video"
        );
    }

    #[test]
    fn extracts_import_id_from_known_wrappers() {
        assert_eq!(extract_id(&json!({ "mediaItem": { "id": 55 } })), Some(55));
        assert_eq!(
            extract_id(&json!({ "data": { "title_id": "77" } })),
            Some(77)
        );
    }

    #[test]
    fn decodes_percent_encoded_xsrf_tokens() {
        assert_eq!(percent_decode("abc%2Fdef%2Bghi%3D"), "abc/def+ghi=");
        assert_eq!(percent_decode("plain-token"), "plain-token");
        assert_eq!(percent_decode("bad%2-token"), "bad%2-token");
    }

    #[test]
    fn serializes_shared_video_defaults() {
        let payload = VideoPayload::new(
            "Translator & Editor",
            "https://drive.example/video",
            218,
            123,
            Some(1),
            Some(2),
        );
        let value = video_payload(&payload, "multishare", &payload.url);
        assert_eq!(value["type"], "multishare");
        assert_eq!(value["quality"], "regular");
        assert_eq!(value["language"], "tr");
        assert_eq!(value["machine_translate"], false);
    }
}
