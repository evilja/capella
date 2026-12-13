//! Async client for the OpenAnime catalog and publishing API.
//!
//! The client owns the Vanguard session handshake and, when credentials are
//! configured, the OpenAnime access/refresh-token lifecycle.

pub mod endpoints;

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode, Url, header::CONTENT_TYPE};
use serde::Serialize;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::http::{
    EndpointAuth, EndpointBody, EndpointError, EndpointOptions, EndpointResponse, EndpointSpec,
    apply_endpoint_options, decode_endpoint_response, endpoint_url, find_endpoint, same_origin,
};

pub use endpoints::ENDPOINTS;

const API_BASE: &str = "https://api.openani.me/";
const JIKAN_BASE: &str = "https://api.jikan.moe/v4/";
const WEBSITE_ORIGIN: &str = "https://openani.me";
const LATEST_GATEWAY: &str = "wss://gateway.openani.me/anime/ws";
const WATCH_TOGETHER: &str = "https://socket.openani.me/";
const GATEWAY_SESSION_LIFETIME: Duration = Duration::from_secs(4 * 60 + 30);

/// Events accepted by OpenAnime's Watch Together Socket.IO service.
pub const WATCH_TOGETHER_CLIENT_EVENTS: &[&str] = &[
    "create", "login", "message", "roomData", "navigate", "ban", "kick", "mute", "mod",
];

/// Events consumed from OpenAnime's Watch Together service.
pub const WATCH_TOGETHER_SERVER_EVENTS: &[&str] = &[
    "message",
    "systemMessage",
    "mute",
    "participants",
    "ban",
    "modControl",
    "performNavigate",
    "playerTimestamp",
    "playerState",
    "roomNameUpdated",
    "disconnect",
];

/// Notification SSE event names emitted by the production client.
pub const NOTIFICATION_EVENTS: &[&str] = &["initial", "new"];

/// Errors produced by the OpenAnime client.
#[derive(Debug, Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("could not generate random session input: {0}")]
    Random(String),

    #[error("Vanguard proof generation failed: {0}")]
    Vanguard(#[from] crate::vanp::Error),

    #[error("{service} returned HTTP {status}: {message}")]
    Api {
        service: &'static str,
        status: StatusCode,
        message: String,
    },

    #[error("{service} returned an invalid response: {message}")]
    InvalidResponse {
        service: &'static str,
        message: String,
    },

    #[error("OpenAnime credentials are required for this operation")]
    CredentialsRequired,

    #[error("invalid publishing input: {0}")]
    InvalidInput(String),

    #[error("OpenAnime has no catalog entry with MyAnimeList ID {0}")]
    AnimeNotFound(u64),

    #[error(transparent)]
    Endpoint(#[from] EndpointError),

    #[error("OpenAnime real-time connection failed: {0}")]
    Realtime(#[from] crate::realtime::Error),
}

/// A compact search result returned by OpenAnime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimeSearchResult {
    pub id: Option<String>,
    pub slug: String,
    pub english: Option<String>,
    pub turkish: Option<String>,
    pub romaji: Option<String>,
}

/// An exact OpenAnime anime match.
///
/// `raw` retains fields that are not modeled by this crate so additions to the
/// production response remain available to callers.
#[derive(Clone, Debug)]
pub struct Anime {
    pub id: Option<String>,
    pub slug: String,
    pub mal_id: Option<u64>,
    pub english: Option<String>,
    pub turkish: Option<String>,
    pub japanese: Option<String>,
    pub romaji: Option<String>,
    pub media_type: Option<String>,
    pub number_of_episodes: Option<u32>,
    pub raw: Value,
}

/// A public or account-associated OpenAnime fansub.
#[derive(Clone, Debug)]
pub struct Fansub {
    pub id: Option<String>,
    pub name: String,
    pub secure_name: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub raw: Value,
}

/// Editable fansub profile fields.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FansubUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discord: Option<String>,
}

/// The highest player id openani.me's episode form offers.
pub const MAX_PLAYER_NUMBER: u8 = 11;

/// Stable player adapters identified by the OpenAnime publishing UI.
///
/// The numbers are the ids openani.me's own episode form sends (its player
/// list runs OK=1, Sibnet=2, Tau=3, WolfStream=4, Aincrad=5, Google Drive=6,
/// Videa=7, LuluStream=8, RubyVid=9, DailyMotion=10, Everything=11). They were
/// once one higher here, which sent a Google Drive link as a Videa player and
/// a LuluStream link as RubyVid: OpenAnime answered both with
/// `400 Invalid link`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerProvider {
    GoogleDrive,
    Videa,
    LuluStream,
    RubyVid,
    DailyMotion,
    Everything,
    /// Any other OpenAnime adapter, by its id in the supported `1..=11` range.
    Adapter(u8),
}

impl PlayerProvider {
    pub fn number(self) -> u8 {
        match self {
            Self::GoogleDrive => 6,
            Self::Videa => 7,
            Self::LuluStream => 8,
            Self::RubyVid => 9,
            Self::DailyMotion => 10,
            Self::Everything => 11,
            Self::Adapter(number) => number,
        }
    }

    /// Infer one of the documented stable adapters from a URL hostname.
    pub fn from_url(url: &str) -> Option<Self> {
        let url = Url::parse(url).ok()?;
        let host = url.host_str()?.trim_start_matches("www.");
        if host == "drive.google.com" || host == "docs.google.com" {
            Some(Self::GoogleDrive)
        } else if host == "videa.hu" || host.ends_with(".videa.hu") {
            Some(Self::Videa)
        } else if matches!(host, "lulustream.com" | "lulu.st" | "luluvdo.com")
            || host.ends_with(".lulustream.com")
        {
            Some(Self::LuluStream)
        } else if host == "rubyvid.com" || host.ends_with(".rubyvid.com") {
            Some(Self::RubyVid)
        } else if matches!(host, "dailymotion.com" | "dai.ly") || host.ends_with(".dailymotion.com")
        {
            Some(Self::DailyMotion)
        } else {
            None
        }
    }
}

/// Resolution flags expected by the Google Drive adapter. These are the four
/// openani.me's own form offers, and it ticks 1080p and 720p by default.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Resolutions {
    #[serde(rename = "2160p")]
    pub p2160: bool,
    #[serde(rename = "1080p")]
    pub p1080: bool,
    #[serde(rename = "720p")]
    pub p720: bool,
    #[serde(rename = "360p")]
    pub p360: bool,
}

impl Resolutions {
    pub const fn new(p2160: bool, p1080: bool, p720: bool, p360: bool) -> Self {
        Self { p2160, p1080, p720, p360 }
    }

    /// 1080p and 720p: what openani.me's form selects for a Google Drive link.
    pub const fn hd() -> Self {
        Self::new(false, true, true, false)
    }
}

/// Player portion of an OpenAnime episode-source request.
#[derive(Clone, Debug, Serialize)]
pub struct Player {
    number: u8,
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    extra: Option<Value>,
}

impl Player {
    pub fn new(provider: PlayerProvider, url: impl Into<String>) -> Result<Self, Error> {
        let number = provider.number();
        if !(1..=MAX_PLAYER_NUMBER).contains(&number) {
            return Err(Error::InvalidInput(format!(
                "player adapter must be in 1..={MAX_PLAYER_NUMBER}, got {number}"
            )));
        }
        let url = url.into();
        validate_link(&url)?;
        Ok(Self {
            number,
            url,
            extra: None,
        })
    }

    pub fn google_drive(url: impl Into<String>, resolutions: Resolutions) -> Result<Self, Error> {
        Self::new(PlayerProvider::GoogleDrive, url)
            .map(|player| player.with_extra(json!({ "resolutions": resolutions })))
    }

    /// Attach adapter-specific fields without preventing use of future server
    /// options not yet modeled by Capella.
    pub fn with_extra(mut self, extra: Value) -> Self {
        self.extra = Some(extra);
        self
    }

    pub fn number(&self) -> u8 {
        self.number
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Request body for creating one fansub/player source on an episode.
#[derive(Clone, Debug, Serialize)]
pub struct EpisodeSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    contributors: Option<String>,
    #[serde(rename = "fansubSecureName")]
    fansub_secure_name: String,
    player: Player,
}

impl EpisodeSource {
    pub fn new(fansub_secure_name: impl Into<String>, player: Player) -> Result<Self, Error> {
        let fansub_secure_name = fansub_secure_name.into();
        if fansub_secure_name.trim().is_empty() {
            return Err(Error::InvalidInput(
                "fansub secure name cannot be empty".to_owned(),
            ));
        }
        Ok(Self {
            contributors: None,
            fansub_secure_name,
            player,
        })
    }

    pub fn contributors(mut self, contributors: impl Into<String>) -> Self {
        let contributors = contributors.into();
        self.contributors = (!contributors.trim().is_empty()).then_some(contributors);
        self
    }

    pub fn fansub_secure_name(&self) -> &str {
        &self.fansub_secure_name
    }

    pub fn player(&self) -> &Player {
        &self.player
    }
}

/// Result of resolving and publishing by MAL ID in one call.
#[derive(Clone, Debug)]
pub struct PublishedEpisode {
    pub anime: Anime,
    /// OpenAnime's response body. Mutating endpoints occasionally return no
    /// body, represented as `None`.
    pub response: Option<Value>,
}

/// Builder for [`OpenAnimeClient`].
#[derive(Default)]
pub struct OpenAnimeClientBuilder {
    credentials: Option<Credentials>,
    api_base: Option<Url>,
    jikan_base: Option<Url>,
    latest_gateway: Option<Url>,
    watch_together: Option<Url>,
    user_agent: Option<String>,
}

impl OpenAnimeClientBuilder {
    /// Send this `User-Agent` instead of [`crate::BROWSER_USER_AGENT`].
    /// An empty value keeps the default.
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        let user_agent = user_agent.into();
        self.user_agent = Some(user_agent).filter(|value| !value.trim().is_empty());
        self
    }

    pub fn credentials(mut self, email: impl Into<String>, password: impl Into<String>) -> Self {
        self.credentials = Some(Credentials {
            email: email.into(),
            password: password.into(),
        });
        self
    }

    /// Override the main API origin. Primarily useful for integration tests or
    /// a compatible self-hosted deployment.
    pub fn api_base(mut self, api_base: Url) -> Self {
        self.api_base = Some(api_base);
        self
    }

    /// Override the Jikan API origin used only for MAL title aliases.
    pub fn jikan_base(mut self, jikan_base: Url) -> Self {
        self.jikan_base = Some(jikan_base);
        self
    }

    /// Override the latest-episode WebSocket URL.
    pub fn latest_gateway(mut self, latest_gateway: Url) -> Self {
        self.latest_gateway = Some(latest_gateway);
        self
    }

    /// Override the Watch Together Socket.IO origin.
    pub fn watch_together(mut self, watch_together: Url) -> Self {
        self.watch_together = Some(watch_together);
        self
    }

    pub fn build(self) -> Result<OpenAnimeClient, Error> {
        let user_agent = self
            .user_agent
            .as_deref()
            .unwrap_or(crate::BROWSER_USER_AGENT)
            .trim()
            .to_owned();
        reqwest::header::HeaderValue::from_str(&user_agent).map_err(|_| {
            Error::InvalidInput("User-Agent contains characters an HTTP header cannot carry".to_owned())
        })?;
        if let Some(credentials) = &self.credentials
            && (credentials.email.trim().is_empty() || credentials.password.is_empty())
        {
            return Err(Error::InvalidInput(
                "OpenAnime email and password must both be non-empty".to_owned(),
            ));
        }
        let api_base = checked_base_url(
            self.api_base
                .unwrap_or_else(|| Url::parse(API_BASE).expect("valid OpenAnime API URL")),
            "OpenAnime API",
        )?;
        let jikan_base = checked_base_url(
            self.jikan_base
                .unwrap_or_else(|| Url::parse(JIKAN_BASE).expect("valid Jikan API URL")),
            "Jikan API",
        )?;
        let latest_gateway = checked_realtime_url(
            self.latest_gateway
                .unwrap_or_else(|| Url::parse(LATEST_GATEWAY).expect("valid gateway URL")),
            "latest-episode gateway",
        )?;
        let watch_together = checked_realtime_url(
            self.watch_together
                .unwrap_or_else(|| Url::parse(WATCH_TOGETHER).expect("valid Socket.IO URL")),
            "Watch Together",
        )?;
        // OpenAnime's Cloudflare turns away requests that do not look like the
        // site's own browser traffic (an "Attention Required" page on
        // `session/init` before Vanguard is reached), and its owner asked for
        // clients to present themselves as a browser on openani.me.
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .user_agent(user_agent.as_str())
            .default_headers(browser_headers())
            .build()?;
        let stream_http = reqwest::Client::builder()
            .use_rustls_tls()
            .connect_timeout(Duration::from_secs(20))
            .user_agent(user_agent.as_str())
            .default_headers(browser_headers())
            .build()?;
        Ok(OpenAnimeClient {
            inner: Arc::new(Inner {
                http,
                stream_http,
                api_base,
                jikan_base,
                latest_gateway,
                watch_together,
                credentials: self.credentials,
                gateway: Mutex::new(None),
                auth: Mutex::new(None),
            }),
        })
    }
}

// The headers openani.me's own pages send with an API request. A request
// that sets one of them itself (the realtime handshakes set `Origin`) keeps
// its own value.
fn browser_headers() -> reqwest::header::HeaderMap {
    use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, ORIGIN, REFERER};
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("tr-TR,tr;q=0.9,en-US;q=0.8,en;q=0.7"));
    headers.insert(ORIGIN, HeaderValue::from_static(WEBSITE_ORIGIN));
    headers.insert(REFERER, HeaderValue::from_static("https://openani.me/"));
    headers
}

/// Cloneable asynchronous OpenAnime API client.
#[derive(Clone)]
pub struct OpenAnimeClient {
    inner: Arc<Inner>,
}

impl OpenAnimeClient {
    pub fn builder() -> OpenAnimeClientBuilder {
        OpenAnimeClientBuilder::default()
    }

    /// Construct an anonymous catalog client.
    pub fn new() -> Result<Self, Error> {
        Self::builder().build()
    }

    /// Construct a client capable of authenticated publishing.
    pub fn with_credentials(
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::builder().credentials(email, password).build()
    }

    /// Authenticate now instead of waiting for the first publishing request.
    pub async fn authenticate(&self) -> Result<(), Error> {
        self.access_token().await.map(|_| ())
    }

    /// Every HTTP route documented in `OPENANI_API.md`.
    pub const fn endpoint_catalog() -> &'static [EndpointSpec] {
        ENDPOINTS
    }

    /// Execute one route from the complete OpenAnime endpoint catalog. Every
    /// normal API request receives a fresh Vanguard proof; user endpoints also
    /// participate in access-token refresh and login fallback.
    pub async fn request_endpoint(
        &self,
        key: &str,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let endpoint = find_endpoint(ENDPOINTS, key).ok_or_else(|| {
            EndpointError::InvalidInput(format!("unknown OpenAnime endpoint `{key}`"))
        })?;
        self.execute_endpoint(endpoint, options).await
    }

    /// Open any streaming catalog endpoint as an SSE-style event queue. This
    /// covers AI search, notification SSE, and the device-auth (`/dag`) stream
    /// while retaining the catalog's Vanguard/user authentication policy.
    pub async fn stream_endpoint(
        &self,
        key: &str,
        options: &EndpointOptions,
    ) -> Result<crate::realtime::Connection, Error> {
        let endpoint = find_endpoint(ENDPOINTS, key).ok_or_else(|| {
            EndpointError::InvalidInput(format!("unknown OpenAnime endpoint `{key}`"))
        })?;
        let auth = options.auth.unwrap_or(endpoint.auth);
        if matches!(
            auth,
            EndpointAuth::Token
                | EndpointAuth::Xsrf
                | EndpointAuth::OptionalSession
                | EndpointAuth::Session
                | EndpointAuth::Role
        ) {
            return Err(EndpointError::InvalidInput(format!(
                "authentication mode {auth:?} does not apply to OpenAnime"
            ))
            .into());
        }
        let url = endpoint_url(&self.inner.api_base, endpoint.path, &options.path_params)?;
        if !same_origin(&url, &self.inner.api_base)
            && matches!(auth, EndpointAuth::OptionalUser | EndpointAuth::User)
        {
            return Err(EndpointError::InvalidInput(
                "OpenAnime user credentials cannot be sent to a cross-origin endpoint".to_owned(),
            )
            .into());
        }
        for attempt in 0..2 {
            let gateway = if matches!(
                auth,
                EndpointAuth::Gateway | EndpointAuth::OptionalUser | EndpointAuth::User
            ) {
                Some(self.gateway_token().await?)
            } else {
                None
            };
            let access = match auth {
                EndpointAuth::User => Some(self.access_token().await?),
                EndpointAuth::OptionalUser => self
                    .inner
                    .auth
                    .lock()
                    .await
                    .as_ref()
                    .map(|tokens| tokens.access.clone()),
                _ => None,
            };
            let mut request = self
                .inner
                .stream_http
                .request(endpoint.method.into(), url.clone())
                .header(
                    "Accept",
                    "text/event-stream, application/json, text/plain, */*",
                );
            if let Some(gateway) = gateway {
                request = request.header("Gateway-Token", gateway);
            }
            if let Some(access) = &access {
                request = request.header("Authorization", access);
            }
            request = apply_endpoint_options(request, options)?;
            let response = request.send().await?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 && access.is_some() {
                self.renew_auth(access.as_deref()).await?;
                continue;
            }
            return crate::realtime::Connection::sse(response)
                .await
                .map_err(Error::from);
        }
        unreachable!("OpenAnime stream authentication loop always returns")
    }

    /// Connect the uploader/admin latest-episode WebSocket and authenticate it
    /// with operation 4. Incoming operation 5 payloads are returned by the
    /// generic real-time event queue.
    pub async fn latest_episode_gateway(&self) -> Result<crate::realtime::Connection, Error> {
        let token = self.access_token().await?;
        let headers = BTreeMap::from([("Origin".to_owned(), WEBSITE_ORIGIN.to_owned())]);
        let connection =
            crate::realtime::Connection::websocket(self.inner.latest_gateway.as_str(), &headers)
                .await?;
        connection
            .send_json(&json!({ "op": 4, "d": { "token": token } }))
            .await?;
        Ok(connection)
    }

    /// Connect the Watch Together Socket.IO service. Use `emit` for all
    /// documented `create`, `login`, `message`, `roomData`, navigation, and
    /// moderation events.
    pub async fn watch_together(&self) -> Result<crate::realtime::Connection, Error> {
        let gateway = self.gateway_token().await?;
        let headers = BTreeMap::from([
            ("Gateway-Token".to_owned(), gateway),
            ("Origin".to_owned(), WEBSITE_ORIGIN.to_owned()),
        ]);
        crate::realtime::Connection::socket_io(self.inner.watch_together.as_str(), &headers)
            .await
            .map_err(Error::from)
    }

    /// Create and authenticate a Watch Together room. The resulting
    /// connection emits the room creation result through its normal event
    /// queue.
    pub async fn create_watch_together(
        &self,
        anime: Value,
        timestamp: f64,
    ) -> Result<crate::realtime::Connection, Error> {
        validate_watch_payload(&anime, timestamp)?;
        let token = self.access_token().await?;
        let connection = self.watch_together().await?;
        connection
            .emit(
                "create",
                &[json!({
                    "token": token,
                    "anime": anime,
                    "timestamp": timestamp,
                })],
            )
            .await?;
        Ok(connection)
    }

    /// Join and authenticate an existing Watch Together room.
    pub async fn join_watch_together(
        &self,
        room_code: &str,
        password: Option<&str>,
        anime: Value,
        timestamp: f64,
    ) -> Result<crate::realtime::Connection, Error> {
        validate_nonempty(room_code, "Watch Together room code")?;
        validate_watch_payload(&anime, timestamp)?;
        let token = self.access_token().await?;
        let connection = self.watch_together().await?;
        let mut payload = json!({
            "token": token,
            "roomId": format!("room:{room_code}"),
            "anime": anime,
            "timestamp": timestamp,
        });
        if let Some(password) = password.filter(|value| !value.is_empty()) {
            payload["password"] = json!(password);
        }
        connection.emit("login", &[payload]).await?;
        Ok(connection)
    }

    /// Open the authenticated notification SSE stream.
    pub async fn notification_stream(&self) -> Result<crate::realtime::Connection, Error> {
        let url = self.api_url(&["user", "notifications", "sse"])?;
        for attempt in 0..2 {
            let gateway = self.gateway_token().await?;
            let token = self.access_token().await?;
            let response = self
                .inner
                .stream_http
                .get(url.clone())
                .header("Gateway-Token", gateway)
                .header("Authorization", &token)
                .header("Accept", "text/event-stream")
                .send()
                .await?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.renew_auth(Some(&token)).await?;
                continue;
            }
            return crate::realtime::Connection::sse(response)
                .await
                .map_err(Error::from);
        }
        unreachable!("OpenAnime SSE authentication loop always returns")
    }

    /// Open the streamed AI-search endpoint. Supplying a challenge token uses
    /// the documented POST form; otherwise a GET stream is opened.
    pub async fn ai_search_stream(
        &self,
        query: &str,
        mode: &str,
        challenge_token: Option<&str>,
    ) -> Result<crate::realtime::Connection, Error> {
        validate_nonempty(query, "AI search query")?;
        validate_nonempty(mode, "AI search mode")?;
        let url = self.api_url(&["anime", "ai-search"])?;
        let gateway = self.gateway_token().await?;
        let mut request = self
            .inner
            .stream_http
            .request(
                if challenge_token.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                url,
            )
            .header("Gateway-Token", gateway)
            .header("Accept", "text/event-stream")
            .query(&[("q", query), ("mode", mode)]);
        if let Some(token) = challenge_token {
            request = request.json(&json!({ "tk": token }));
        }
        let response = request.send().await?;
        crate::realtime::Connection::sse(response)
            .await
            .map_err(Error::from)
    }

    /// Search the OpenAnime catalog by title.
    pub async fn search(&self, query: &str) -> Result<Vec<AnimeSearchResult>, Error> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let url = self.api_url(&["anime", "search"])?;
        let value = self
            .request_json(Method::GET, url, Some(&[("q", query)]), None, false)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "search returned an empty body".to_owned(),
            })?;
        let items = value.as_array().ok_or_else(|| Error::InvalidResponse {
            service: "OpenAnime",
            message: "search response was not an array".to_owned(),
        })?;
        Ok(items.iter().filter_map(search_result_from_value).collect())
    }

    /// Fetch one OpenAnime anime by its stable slug.
    pub async fn anime(&self, slug: &str) -> Result<Anime, Error> {
        validate_nonempty(slug, "anime slug")?;
        let url = self.api_url(&["anime", slug])?;
        let value = self
            .request_json(Method::GET, url, None, None, false)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "anime detail returned an empty body".to_owned(),
            })?;
        anime_from_value(value)
    }

    /// List public fansub templates.
    pub async fn public_fansubs(&self) -> Result<Vec<Fansub>, Error> {
        let url = self.api_url(&["fansub", "all"])?;
        let value = self
            .request_json(Method::GET, url, None, None, false)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "fansub list returned an empty body".to_owned(),
            })?;
        fansubs_from_value(value)
    }

    /// List fansubs available to the authenticated account.
    pub async fn available_fansubs(&self) -> Result<Vec<Fansub>, Error> {
        let url = self.api_url(&["user", "fansubs"])?;
        let value = self
            .request_json(Method::GET, url, None, None, true)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "account fansub list returned an empty body".to_owned(),
            })?;
        fansubs_from_value(value)
    }

    /// Return the authenticated user object, including uploader/admin flags.
    pub async fn current_user(&self) -> Result<Value, Error> {
        self.required_json(Method::GET, &["user"], None, true, "current user")
            .await
    }

    /// Fetch one fansub by ID or secure name.
    pub async fn fansub(&self, id_or_secure_name: &str) -> Result<Fansub, Error> {
        validate_nonempty(id_or_secure_name, "fansub identifier")?;
        let value = self
            .required_json(
                Method::GET,
                &["fansub", id_or_secure_name],
                None,
                false,
                "fansub detail",
            )
            .await?;
        fansub_from_value(value)
    }

    /// Create a fansub owned by the authenticated account.
    pub async fn create_fansub(&self, name: &str) -> Result<Option<Value>, Error> {
        validate_nonempty(name, "fansub name")?;
        self.mutate_json(Method::POST, &["fansub"], json!({ "name": name }))
            .await
    }

    /// Update editable profile fields on a fansub.
    pub async fn update_fansub(
        &self,
        id_or_secure_name: &str,
        update: &FansubUpdate,
    ) -> Result<Option<Value>, Error> {
        validate_nonempty(id_or_secure_name, "fansub identifier")?;
        if update.name.is_none()
            && update.about.is_none()
            && update.website.is_none()
            && update.discord.is_none()
        {
            return Err(Error::InvalidInput(
                "fansub update must contain at least one field".to_owned(),
            ));
        }
        let body =
            serde_json::to_value(update).map_err(|error| Error::InvalidInput(error.to_string()))?;
        self.mutate_json(Method::PATCH, &["fansub", id_or_secure_name], body)
            .await
    }

    /// Return the staff list for a fansub.
    pub async fn fansub_members(&self, fansub_id: &str) -> Result<Value, Error> {
        validate_nonempty(fansub_id, "fansub ID")?;
        self.required_json(
            Method::GET,
            &["fansub", fansub_id, "members"],
            None,
            true,
            "fansub members",
        )
        .await
    }

    /// Add an account to a fansub by username or user ID.
    pub async fn add_fansub_member(
        &self,
        fansub_id: &str,
        username_or_user_id: &str,
    ) -> Result<Option<Value>, Error> {
        validate_nonempty(fansub_id, "fansub ID")?;
        validate_nonempty(username_or_user_id, "user identifier")?;
        self.mutate_json(
            Method::POST,
            &["fansub", fansub_id, "members", username_or_user_id],
            json!({}),
        )
        .await
    }

    /// Change a fansub member's role.
    pub async fn update_fansub_member_role(
        &self,
        fansub_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<Option<Value>, Error> {
        validate_nonempty(fansub_id, "fansub ID")?;
        validate_nonempty(user_id, "user ID")?;
        validate_nonempty(role, "fansub role")?;
        self.mutate_json(
            Method::PATCH,
            &["fansub", fansub_id, "members", user_id, "role"],
            json!({ "role": role }),
        )
        .await
    }

    /// Remove a member from a fansub.
    pub async fn remove_fansub_member(
        &self,
        fansub_id: &str,
        user_id: &str,
    ) -> Result<Option<Value>, Error> {
        validate_nonempty(fansub_id, "fansub ID")?;
        validate_nonempty(user_id, "user ID")?;
        self.mutate_json(
            Method::DELETE,
            &["fansub", fansub_id, "members", user_id],
            json!({}),
        )
        .await
    }

    /// Fetch a season payload, including its episode list.
    pub async fn season(&self, slug: &str, season: u32) -> Result<Value, Error> {
        validate_episode_location(slug, season, None)?;
        let season = season.to_string();
        self.required_json(
            Method::GET,
            &["anime", slug, "season", &season],
            None,
            false,
            "season detail",
        )
        .await
    }

    /// Fetch an episode payload and its available fansub sources.
    pub async fn episode(
        &self,
        slug: &str,
        season: u32,
        episode: u32,
        fansub_id: Option<&str>,
    ) -> Result<Value, Error> {
        validate_episode_location(slug, season, Some(episode))?;
        if let Some(fansub_id) = fansub_id {
            validate_nonempty(fansub_id, "fansub ID")?;
        }
        let season = season.to_string();
        let episode = episode.to_string();
        let query = fansub_id.map(|fansub| [("fansub", fansub)]);
        let url = self.api_url(&["anime", slug, "season", &season, "episode", &episode])?;
        self.request_json(
            Method::GET,
            url,
            query.as_ref().map(|query| query.as_slice()),
            None,
            false,
        )
        .await?
        .ok_or_else(|| Error::InvalidResponse {
            service: "OpenAnime",
            message: "episode detail returned an empty body".to_owned(),
        })
    }

    /// Resolve an exact OpenAnime catalog entry from a MAL ID.
    ///
    /// Jikan is queried only for title aliases. OpenAnime search candidates are
    /// then fetched and accepted only when their detail response has the exact
    /// requested `malID`.
    pub async fn resolve_mal_id(&self, mal_id: u64) -> Result<Anime, Error> {
        if mal_id == 0 {
            return Err(Error::InvalidInput(
                "MAL ID must be greater than zero".to_owned(),
            ));
        }
        let titles = self.mal_titles(mal_id).await?;
        self.resolve_from_titles(mal_id, titles.iter().map(String::as_str))
            .await
    }

    /// Resolve with a caller-provided title, avoiding a Jikan request. This is
    /// useful for Pandora metadata, which already stores both MAL ID and title.
    pub async fn resolve_mal_id_with_title(
        &self,
        mal_id: u64,
        title: &str,
    ) -> Result<Anime, Error> {
        if mal_id == 0 {
            return Err(Error::InvalidInput(
                "MAL ID must be greater than zero".to_owned(),
            ));
        }
        if title.trim().is_empty() {
            return self.resolve_mal_id(mal_id).await;
        }
        self.resolve_from_titles(mal_id, [title]).await
    }

    /// Publish a link to an already-resolved anime slug.
    pub async fn publish_episode(
        &self,
        slug: &str,
        season: u32,
        episode: u32,
        source: &EpisodeSource,
    ) -> Result<Option<Value>, Error> {
        validate_episode_path(slug, season, episode)?;
        let season = season.to_string();
        let episode = episode.to_string();
        let body =
            serde_json::to_value(source).map_err(|error| Error::InvalidInput(error.to_string()))?;
        self.mutate_json(
            Method::POST,
            &["anime", slug, "season", &season, "episode", &episode],
            body,
        )
        .await
    }

    /// Delete an entire fansub source, or only one resolution when supplied.
    pub async fn delete_episode_source(
        &self,
        slug: &str,
        season: u32,
        episode: u32,
        fansub_secure_name: &str,
        resolution: Option<u16>,
    ) -> Result<Option<Value>, Error> {
        validate_episode_path(slug, season, episode)?;
        validate_nonempty(fansub_secure_name, "fansub secure name")?;
        if resolution == Some(0) {
            return Err(Error::InvalidInput(
                "resolution must be greater than zero".to_owned(),
            ));
        }
        let season = season.to_string();
        let episode = episode.to_string();
        let mut body = json!({ "fansubSecureName": fansub_secure_name });
        if let Some(resolution) = resolution {
            body["resolution"] = json!(resolution);
        }
        self.mutate_json(
            Method::DELETE,
            &["anime", slug, "season", &season, "episode", &episode],
            body,
        )
        .await
    }

    /// Upload or replace ASS subtitle content for one fansub source.
    pub async fn upload_ass_subtitle(
        &self,
        slug: &str,
        season: u32,
        episode: u32,
        fansub_secure_name: &str,
        content: &str,
        contributors: Option<&str>,
    ) -> Result<Option<Value>, Error> {
        validate_episode_path(slug, season, episode)?;
        validate_nonempty(fansub_secure_name, "fansub secure name")?;
        let season = season.to_string();
        let episode = episode.to_string();
        let mut body = json!({ "type": "ass", "content": content });
        if let Some(contributors) = contributors {
            body["contributors"] = json!(contributors);
        }
        self.mutate_json(
            Method::POST,
            &[
                "anime",
                slug,
                "season",
                &season,
                "episode",
                &episode,
                "subtitles",
                fansub_secure_name,
            ],
            body,
        )
        .await
    }

    /// Read processed ASS subtitle data for one fansub source.
    pub async fn ass_subtitle(
        &self,
        slug: &str,
        season: u32,
        episode: u32,
        fansub_secure_name: &str,
    ) -> Result<Value, Error> {
        validate_episode_path(slug, season, episode)?;
        validate_nonempty(fansub_secure_name, "fansub secure name")?;
        let season = season.to_string();
        let episode = episode.to_string();
        let url = self.api_url(&[
            "anime",
            slug,
            "season",
            &season,
            "episode",
            &episode,
            "subtitles",
            fansub_secure_name,
        ])?;
        self.request_json(Method::GET, url, Some(&[("type", "ass")]), None, false)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "subtitle response returned an empty body".to_owned(),
            })
    }

    /// Resolve a MAL ID and publish a link in one operation.
    pub async fn publish_episode_by_mal_id(
        &self,
        mal_id: u64,
        season: u32,
        episode: u32,
        source: &EpisodeSource,
    ) -> Result<PublishedEpisode, Error> {
        let anime = self.resolve_mal_id(mal_id).await?;
        let response = self
            .publish_episode(&anime.slug, season, episode, source)
            .await?;
        Ok(PublishedEpisode { anime, response })
    }

    /// Resolve using an already-known title and publish without contacting
    /// Jikan. Intended for Pandora's `{ mal_id, name }` channel metadata.
    pub async fn publish_episode_by_mal_id_with_title(
        &self,
        mal_id: u64,
        title: &str,
        season: u32,
        episode: u32,
        source: &EpisodeSource,
    ) -> Result<PublishedEpisode, Error> {
        let anime = self.resolve_mal_id_with_title(mal_id, title).await?;
        let response = self
            .publish_episode(&anime.slug, season, episode, source)
            .await?;
        Ok(PublishedEpisode { anime, response })
    }

    async fn execute_endpoint(
        &self,
        endpoint: &EndpointSpec,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let auth = options.auth.unwrap_or(endpoint.auth);
        if matches!(
            auth,
            EndpointAuth::Token
                | EndpointAuth::Xsrf
                | EndpointAuth::OptionalSession
                | EndpointAuth::Session
                | EndpointAuth::Role
        ) {
            return Err(EndpointError::InvalidInput(format!(
                "authentication mode {auth:?} does not apply to OpenAnime"
            ))
            .into());
        }
        let url = endpoint_url(&self.inner.api_base, endpoint.path, &options.path_params)?;
        if !same_origin(&url, &self.inner.api_base)
            && matches!(auth, EndpointAuth::OptionalUser | EndpointAuth::User)
        {
            return Err(EndpointError::InvalidInput(
                "OpenAnime user credentials cannot be sent to a cross-origin endpoint".to_owned(),
            )
            .into());
        }
        let mut effective = options.clone();
        if effective.body.is_none()
            && effective.form.is_empty()
            && effective.files.is_empty()
            && effective.body_base64.is_none()
            && matches!(endpoint.path, "/user/refresh" | "/user/logout")
            && let Some(refresh) = self
                .inner
                .auth
                .lock()
                .await
                .as_ref()
                .map(|tokens| tokens.refresh.clone())
        {
            effective.body = Some(json!({ "refreshToken": refresh }));
        }

        let attempts = if matches!(auth, EndpointAuth::User | EndpointAuth::OptionalUser) {
            2
        } else {
            1
        };
        for attempt in 0..attempts {
            let gateway = if matches!(
                auth,
                EndpointAuth::Gateway | EndpointAuth::OptionalUser | EndpointAuth::User
            ) {
                Some(self.gateway_token().await?)
            } else {
                None
            };
            let access = match auth {
                EndpointAuth::User => Some(self.access_token().await?),
                EndpointAuth::OptionalUser => self
                    .inner
                    .auth
                    .lock()
                    .await
                    .as_ref()
                    .map(|tokens| tokens.access.clone()),
                _ => None,
            };
            let mut request = self.inner.http.request(endpoint.method.into(), url.clone());
            if let Some(gateway) = gateway {
                request = request.header("Gateway-Token", gateway);
            }
            if let Some(access) = &access {
                request = request.header("Authorization", access);
            }
            if let Some(referer) = &effective.referer {
                request = request.header("Referer", referer);
            }
            request = apply_endpoint_options(request, &effective)?;
            let response = request.send().await?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED
                && attempt == 0
                && access.is_some()
                && matches!(auth, EndpointAuth::User | EndpointAuth::OptionalUser)
            {
                self.renew_auth(access.as_deref()).await?;
                continue;
            }
            let mut allowed = effective.allow_status.clone();
            if status.is_redirection() {
                allowed.push(status.as_u16());
            }
            let decoded = decode_endpoint_response(
                response,
                effective.response.unwrap_or(endpoint.response),
                &allowed,
            )
            .await?;

            if let EndpointBody::Json(value) = &decoded.body
                && matches!(
                    endpoint.path,
                    "/user/auth" | "/user/refresh" | "/user/verify"
                )
                && let Some(tokens) = auth_tokens_from_value(value)
            {
                *self.inner.auth.lock().await = Some(tokens);
            }
            if (endpoint.path == "/user/logout" && endpoint.method == crate::http::HttpMethod::Post)
                || (endpoint.path == "/user" && endpoint.method == crate::http::HttpMethod::Delete)
            {
                *self.inner.auth.lock().await = None;
            }
            return Ok(decoded);
        }
        unreachable!("OpenAnime endpoint retry loop always returns")
    }

    async fn resolve_from_titles<'a>(
        &self,
        mal_id: u64,
        titles: impl IntoIterator<Item = &'a str>,
    ) -> Result<Anime, Error> {
        let mut seen_slugs = HashSet::new();
        for title in titles {
            if title.trim().is_empty() {
                continue;
            }
            for hit in self.search(title).await? {
                if !seen_slugs.insert(hit.slug.clone()) {
                    continue;
                }
                let anime = self.anime(&hit.slug).await?;
                if anime.mal_id == Some(mal_id) {
                    return Ok(anime);
                }
            }
        }
        Err(Error::AnimeNotFound(mal_id))
    }

    async fn mal_titles(&self, mal_id: u64) -> Result<Vec<String>, Error> {
        let id = mal_id.to_string();
        let url = append_segments(&self.inner.jikan_base, &["anime", &id])?;
        let response = self.inner.http.get(url).send().await?;
        let value =
            decode_response(response, "Jikan")
                .await?
                .ok_or_else(|| Error::InvalidResponse {
                    service: "Jikan",
                    message: "anime lookup returned an empty body".to_owned(),
                })?;
        let data = value.get("data").ok_or_else(|| Error::InvalidResponse {
            service: "Jikan",
            message: "anime lookup did not contain `data`".to_owned(),
        })?;
        let mut titles = Vec::new();
        for field in ["title_english", "title", "title_japanese"] {
            if let Some(title) = data.get(field).and_then(Value::as_str) {
                push_unique(&mut titles, title);
            }
        }
        if let Some(items) = data.get("titles").and_then(Value::as_array) {
            for item in items {
                if let Some(title) = item.get("title").and_then(Value::as_str) {
                    push_unique(&mut titles, title);
                }
            }
        }
        if let Some(items) = data.get("title_synonyms").and_then(Value::as_array) {
            for item in items {
                if let Some(title) = item.as_str() {
                    push_unique(&mut titles, title);
                }
            }
        }
        if titles.is_empty() {
            return Err(Error::InvalidResponse {
                service: "Jikan",
                message: "anime lookup contained no usable titles".to_owned(),
            });
        }
        Ok(titles)
    }

    async fn request_json(
        &self,
        method: Method,
        url: Url,
        query: Option<&[(&str, &str)]>,
        body: Option<Value>,
        authenticated: bool,
    ) -> Result<Option<Value>, Error> {
        for attempt in 0..2 {
            let gateway = self.gateway_token().await?;
            let access_token = if authenticated {
                Some(self.access_token().await?)
            } else {
                None
            };
            let mut request = self
                .inner
                .http
                .request(method.clone(), url.clone())
                .header("Gateway-Token", gateway);
            if let Some(query) = query {
                request = request.query(query);
            }
            if let Some(token) = &access_token {
                request = request.header("Authorization", token);
            }
            if let Some(body) = &body {
                request = request.json(body);
            }
            let response = request.send().await?;
            if authenticated && response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.renew_auth(access_token.as_deref()).await?;
                continue;
            }
            return decode_response(response, "OpenAnime").await;
        }
        unreachable!("request retry loop always returns")
    }

    async fn gateway_token(&self) -> Result<String, Error> {
        let mut state = self.inner.gateway.lock().await;
        let expired = state
            .as_ref()
            .map(|session: &GatewaySession| session.created.elapsed() >= GATEWAY_SESSION_LIFETIME)
            .unwrap_or(true);
        if expired {
            let url = self.api_url(&["session", "init"])?;
            let response = self
                .inner
                .http
                .post(url)
                .json(&json!({ "cr": random_uuid()? }))
                .send()
                .await?;
            let value = decode_response(response, "OpenAnime Vanguard")
                .await?
                .ok_or_else(|| Error::InvalidResponse {
                    service: "OpenAnime Vanguard",
                    message: "session initialization returned an empty body".to_owned(),
                })?;
            let session_id = value
                .get("sessionId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| Error::InvalidResponse {
                    service: "OpenAnime Vanguard",
                    message: "session initialization did not return `sessionId`".to_owned(),
                })?
                .to_owned();
            *state = Some(GatewaySession {
                session_id,
                created: Instant::now(),
            });
        }
        let session_id = &state
            .as_ref()
            .expect("gateway session initialized")
            .session_id;
        crate::vanp::gateway_token(session_id).map_err(Error::from)
    }

    async fn access_token(&self) -> Result<String, Error> {
        let mut state = self.inner.auth.lock().await;
        if let Some(tokens) = state.as_ref() {
            return Ok(tokens.access.clone());
        }
        let tokens = self.login().await?;
        let access = tokens.access.clone();
        *state = Some(tokens);
        Ok(access)
    }

    async fn renew_auth(&self, rejected: Option<&str>) -> Result<(), Error> {
        let mut state = self.inner.auth.lock().await;
        if let (Some(rejected), Some(current)) = (rejected, state.as_ref())
            && current.access != rejected
        {
            return Ok(());
        }
        if let Some(refresh_token) = state.as_ref().map(|tokens| tokens.refresh.clone()) {
            match self
                .auth_exchange("refresh", json!({ "refreshToken": refresh_token }))
                .await
            {
                Ok(tokens) => {
                    *state = Some(tokens);
                    return Ok(());
                }
                Err(Error::Api {
                    status: StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED,
                    ..
                }) => {}
                Err(error) => return Err(error),
            }
        }
        *state = Some(self.login().await?);
        Ok(())
    }

    async fn login(&self) -> Result<AuthTokens, Error> {
        let credentials = self
            .inner
            .credentials
            .as_ref()
            .ok_or(Error::CredentialsRequired)?;
        self.auth_exchange(
            "auth",
            json!({ "email": credentials.email, "password": credentials.password }),
        )
        .await
    }

    async fn auth_exchange(&self, action: &str, body: Value) -> Result<AuthTokens, Error> {
        let url = self.api_url(&["user", action])?;
        let gateway = self.gateway_token().await?;
        let response = self
            .inner
            .http
            .post(url)
            .header("Gateway-Token", gateway)
            .json(&body)
            .send()
            .await?;
        let value = decode_response(response, "OpenAnime")
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "authentication returned an empty body".to_owned(),
            })?;
        let access = value
            .get("token")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "authentication did not return `token`".to_owned(),
            })?
            .to_owned();
        let refresh = value
            .get("refreshToken")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: "authentication did not return `refreshToken`".to_owned(),
            })?
            .to_owned();
        Ok(AuthTokens { access, refresh })
    }

    async fn required_json(
        &self,
        method: Method,
        segments: &[&str],
        body: Option<Value>,
        authenticated: bool,
        description: &str,
    ) -> Result<Value, Error> {
        let url = self.api_url(segments)?;
        self.request_json(method, url, None, body, authenticated)
            .await?
            .ok_or_else(|| Error::InvalidResponse {
                service: "OpenAnime",
                message: format!("{description} returned an empty body"),
            })
    }

    async fn mutate_json(
        &self,
        method: Method,
        segments: &[&str],
        body: Value,
    ) -> Result<Option<Value>, Error> {
        let url = self.api_url(segments)?;
        self.request_json(method, url, None, Some(body), true).await
    }

    fn api_url(&self, segments: &[&str]) -> Result<Url, Error> {
        append_segments(&self.inner.api_base, segments)
    }
}

struct Inner {
    http: reqwest::Client,
    stream_http: reqwest::Client,
    api_base: Url,
    jikan_base: Url,
    latest_gateway: Url,
    watch_together: Url,
    credentials: Option<Credentials>,
    gateway: Mutex<Option<GatewaySession>>,
    auth: Mutex<Option<AuthTokens>>,
}

struct Credentials {
    email: String,
    password: String,
}

struct GatewaySession {
    session_id: String,
    created: Instant,
}

#[derive(Clone)]
struct AuthTokens {
    access: String,
    refresh: String,
}

fn checked_realtime_url(url: Url, description: &str) -> Result<Url, Error> {
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") || url.host_str().is_none() {
        return Err(Error::InvalidInput(format!(
            "{description} URL must be absolute HTTP(S) or WS(S)"
        )));
    }
    Ok(url)
}

fn checked_base_url(url: Url, description: &str) -> Result<Url, Error> {
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::InvalidInput(format!(
            "{description} base URL must be an absolute HTTP(S) URL"
        )));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(Error::InvalidInput(format!(
            "{description} base URL cannot contain a query or fragment"
        )));
    }
    Ok(url)
}

fn auth_tokens_from_value(value: &Value) -> Option<AuthTokens> {
    let value = if value.get("token").is_some() {
        value
    } else {
        value.get("data")?
    };
    let access = value.get("token")?.as_str()?.trim();
    let refresh = value.get("refreshToken")?.as_str()?.trim();
    if access.is_empty() || refresh.is_empty() {
        return None;
    }
    Some(AuthTokens {
        access: access.to_owned(),
        refresh: refresh.to_owned(),
    })
}

fn append_segments(base: &Url, segments: &[&str]) -> Result<Url, Error> {
    let mut url = base.clone();
    let mut path = url
        .path_segments_mut()
        .map_err(|_| Error::InvalidInput(format!("URL cannot be a base: {base}")))?;
    path.pop_if_empty();
    path.extend(segments);
    drop(path);
    Ok(url)
}

async fn decode_response(
    response: reqwest::Response,
    service: &'static str,
) -> Result<Option<Value>, Error> {
    let status = response.status();
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false);
    let ray = response
        .headers()
        .get("cf-ray")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = response.bytes().await?;
    if !status.is_success() {
        let message = cloudflare_block_message(&bytes, ray.as_deref())
            .unwrap_or_else(|| api_message(&bytes, is_json));
        return Err(Error::Api {
            service,
            status,
            message,
        });
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    if !is_json {
        return Err(Error::InvalidResponse {
            service,
            message: "expected application/json content".to_owned(),
        });
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| Error::InvalidResponse {
            service,
            message: format!("invalid JSON: {error}"),
        })
}

// Cloudflare's block page is several kilobytes of HTML whose first 500
// characters say nothing. The Ray ID alone is enough for the site's owner to
// find the event in Security -> Events. The page also prints the client IP it
// saw, which is deliberately left out: this message reaches chat and logs, and
// the caller's address is not something to publish there.
fn cloudflare_block_message(bytes: &[u8], ray: Option<&str>) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    if !text.contains("Attention Required! | Cloudflare") && !text.contains("cf-error-details") {
        return None;
    }
    let between = |start: &str, end: &str| {
        let from = text.find(start)? + start.len();
        let len = text[from..].find(end)?;
        Some(text[from..from + len].trim().to_owned()).filter(|value| !value.is_empty())
    };
    let ray = ray
        .map(|ray| ray.to_owned())
        .or_else(|| between("Cloudflare Ray ID: <strong class=\"font-semibold\">", "<"));
    let mut message = "blocked by the site's Cloudflare firewall".to_owned();
    if let Some(ray) = ray {
        message.push_str(&format!(", Ray ID {ray}"));
    }
    Some(message)
}

fn api_message(bytes: &[u8], is_json: bool) -> String {
    if is_json && let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        let fields = ["message", "error", "code"];
        let parts = fields
            .iter()
            .filter_map(|field| value.get(field).and_then(Value::as_str))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        if !parts.is_empty() {
            return parts.join(": ");
        }
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.is_empty() {
        "empty response".to_owned()
    } else {
        text.chars().take(500).collect()
    }
}

fn search_result_from_value(value: &Value) -> Option<AnimeSearchResult> {
    Some(AnimeSearchResult {
        id: string_field(value, &["id", "_id"]),
        slug: value.get("slug")?.as_str()?.to_owned(),
        english: string_field(value, &["english"]),
        turkish: string_field(value, &["turkish"]),
        romaji: string_field(value, &["romaji"]),
    })
}

fn fansubs_from_value(value: Value) -> Result<Vec<Fansub>, Error> {
    let items = value.as_array().ok_or_else(|| Error::InvalidResponse {
        service: "OpenAnime",
        message: "fansub response was not an array".to_owned(),
    })?;
    items.iter().cloned().map(fansub_from_value).collect()
}

fn fansub_from_value(value: Value) -> Result<Fansub, Error> {
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| Error::InvalidResponse {
            service: "OpenAnime",
            message: "fansub response did not contain `name`".to_owned(),
        })?
        .to_owned();
    Ok(Fansub {
        id: string_field(&value, &["id", "_id"]),
        name,
        secure_name: string_field(&value, &["secureName", "secure_name"]),
        avatar: string_field(&value, &["avatar"]),
        banner: string_field(&value, &["banner"]),
        raw: value,
    })
}

fn anime_from_value(value: Value) -> Result<Anime, Error> {
    let slug = value
        .get("slug")
        .and_then(Value::as_str)
        .filter(|slug| !slug.is_empty())
        .ok_or_else(|| Error::InvalidResponse {
            service: "OpenAnime",
            message: "anime detail did not contain `slug`".to_owned(),
        })?
        .to_owned();
    Ok(Anime {
        id: string_field(&value, &["id", "_id"]),
        slug,
        mal_id: integer_field(&value, &["malID", "mal_id"]),
        english: string_field(&value, &["english"]),
        turkish: string_field(&value, &["turkish"]),
        japanese: string_field(&value, &["japanese"]),
        romaji: string_field(&value, &["romaji"]),
        media_type: string_field(&value, &["type"]),
        number_of_episodes: integer_field(&value, &["numberOfEpisodes", "episode_count"])
            .and_then(|number| u32::try_from(number).ok()),
        raw: value,
    })
}

fn string_field(value: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        value
            .get(*name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    })
}

fn integer_field(value: &Value, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| {
        let value = value.get(*name)?;
        value
            .as_u64()
            .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
            .or_else(|| value.as_str().and_then(|number| number.parse().ok()))
    })
}

fn push_unique(values: &mut Vec<String>, candidate: &str) {
    let candidate = candidate.trim();
    if !candidate.is_empty()
        && !values
            .iter()
            .any(|value| value.eq_ignore_ascii_case(candidate))
    {
        values.push(candidate.to_owned());
    }
}

fn validate_watch_payload(anime: &Value, timestamp: f64) -> Result<(), Error> {
    if !anime.is_object() {
        return Err(Error::InvalidInput(
            "Watch Together anime payload must be a JSON object".to_owned(),
        ));
    }
    if !timestamp.is_finite() || timestamp < 0.0 {
        return Err(Error::InvalidInput(
            "Watch Together timestamp must be a finite non-negative number".to_owned(),
        ));
    }
    Ok(())
}

fn validate_link(link: &str) -> Result<(), Error> {
    let url = Url::parse(link)
        .map_err(|error| Error::InvalidInput(format!("invalid player URL: {error}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::InvalidInput(
            "player URL must be an absolute HTTP(S) URL".to_owned(),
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

fn validate_episode_location(slug: &str, season: u32, episode: Option<u32>) -> Result<(), Error> {
    validate_nonempty(slug, "anime slug")?;
    if season == 0 || episode == Some(0) {
        return Err(Error::InvalidInput(
            "season and episode numbers must be greater than zero".to_owned(),
        ));
    }
    Ok(())
}

fn validate_episode_path(slug: &str, season: u32, episode: u32) -> Result<(), Error> {
    validate_episode_location(slug, season, Some(episode))
}

fn random_uuid() -> Result<String, Error> {
    let mut bytes = [0_u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|error| Error::Random(error.to_string()))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn builder_accepts_a_custom_user_agent_and_rejects_a_broken_one() {
        assert!(super::OpenAnimeClient::builder().user_agent("capella-kawari-caramel/0d52b4").build().is_ok());
        assert!(super::OpenAnimeClient::builder().user_agent("").build().is_ok());
        assert!(super::OpenAnimeClient::builder().user_agent("bad\nagent").build().is_err());
    }

    #[test]
    fn cloudflare_block_page_reports_ray_without_ip() {
        let page = br#"<!DOCTYPE html><title>Attention Required! | Cloudflare</title>
<span class="cf-footer-item sm:block sm:mb-1">Cloudflare Ray ID: <strong class="font-semibold">abc123def</strong></span>
<span class="hidden" id="cf-footer-ip">203.0.113.7</span>"#;
        assert_eq!(
            super::cloudflare_block_message(page, None).as_deref(),
            Some("blocked by the site's Cloudflare firewall, Ray ID abc123def")
        );
        assert_eq!(
            super::cloudflare_block_message(page, Some("ff00-FRA")).as_deref(),
            Some("blocked by the site's Cloudflare firewall, Ray ID ff00-FRA")
        );
        assert_eq!(super::cloudflare_block_message(br#"{"message":"no"}"#, None), None);
    }

    use super::*;

    #[test]
    fn complete_endpoint_catalog_is_unique() {
        assert_eq!(ENDPOINTS.len(), 122);
        let keys = ENDPOINTS
            .iter()
            .map(|endpoint| endpoint.key)
            .collect::<HashSet<_>>();
        assert_eq!(keys.len(), ENDPOINTS.len());
        assert!(keys.contains("POST /anime"));
        assert!(keys.contains("GET /user/notifications/sse"));
        assert!(keys.contains("GET https://socket.openani.me/anime-info/{roomCode}"));
    }

    #[test]
    fn recognizes_stable_link_providers() {
        assert_eq!(
            PlayerProvider::from_url("https://drive.google.com/file/d/abc/view"),
            Some(PlayerProvider::GoogleDrive)
        );
        assert_eq!(
            PlayerProvider::from_url("https://www.dailymotion.com/video/abc"),
            Some(PlayerProvider::DailyMotion)
        );
        assert_eq!(PlayerProvider::from_url("https://example.com/video"), None);
    }

    #[test]
    fn serializes_google_drive_episode_payload() {
        let player = Player::google_drive(
            "https://drive.google.com/file/d/abc/view",
            Resolutions::hd(),
        )
        .unwrap();
        let source = EpisodeSource::new("capella-subs", player)
            .unwrap()
            .contributors("Translator / editor");
        let value = serde_json::to_value(source).unwrap();

        assert_eq!(value["fansubSecureName"], "capella-subs");
        assert_eq!(value["contributors"], "Translator / editor");
        assert_eq!(value["player"]["number"], 6);
        assert_eq!(value["player"]["extra"]["resolutions"]["2160p"], false);
        assert_eq!(value["player"]["extra"]["resolutions"]["1080p"], true);
        assert_eq!(value["player"]["extra"]["resolutions"]["720p"], true);
        assert_eq!(value["player"]["extra"]["resolutions"]["360p"], false);
        assert!(value["player"]["extra"]["resolutions"].get("480p").is_none());
    }

    #[test]
    fn parses_numeric_and_string_mal_ids() {
        let numeric = anime_from_value(json!({ "slug": "one", "malID": 123 })).unwrap();
        let string = anime_from_value(json!({ "slug": "two", "malID": "456" })).unwrap();
        assert_eq!(numeric.mal_id, Some(123));
        assert_eq!(string.mal_id, Some(456));
    }

    #[test]
    fn parses_fansubs_and_preserves_raw_fields() {
        let fansub = fansub_from_value(json!({
            "_id": "abc",
            "name": "Capella Subs",
            "secureName": "capella-subs",
            "custom": true
        }))
        .unwrap();
        assert_eq!(fansub.id.as_deref(), Some("abc"));
        assert_eq!(fansub.secure_name.as_deref(), Some("capella-subs"));
        assert_eq!(fansub.raw["custom"], true);
    }

    #[test]
    fn fansub_updates_omit_unset_fields() {
        let update = FansubUpdate {
            about: Some("Fansub profile".to_owned()),
            ..FansubUpdate::default()
        };
        assert_eq!(
            serde_json::to_value(update).unwrap(),
            json!({ "about": "Fansub profile" })
        );
    }

    #[test]
    fn builds_rfc_4122_version_four_uuid() {
        let uuid = random_uuid().unwrap();
        assert_eq!(uuid.len(), 36);
        assert_eq!(&uuid[14..15], "4");
        assert!(matches!(&uuid[19..20], "8" | "9" | "a" | "b"));
    }
}
