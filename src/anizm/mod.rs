//! Async client for Anizm's website-backed catalog and publishing workflow.
//!
//! Anizm does not expose a versioned REST API. This client reproduces the
//! browser's Laravel cookie session, CSRF handling, and stateful staff AJAX
//! forms. Publishing responses intentionally retain their text/HTML body
//! because the production endpoints do not use one stable response format.

pub mod endpoints;

use std::{sync::Arc, time::Duration};

use reqwest::{
    Method, StatusCode, Url,
    cookie::Jar,
    header::{ACCEPT, CONTENT_TYPE, LOCATION, REFERER},
    multipart,
};
use scraper::{Html, Selector};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use tokio::sync::Mutex;

use crate::http::{
    EndpointAuth, EndpointError, EndpointOptions, EndpointResponse, EndpointSpec, ResponseHint,
    apply_endpoint_options, decode_endpoint_response, endpoint_url, find_endpoint, same_origin,
};

pub use endpoints::ENDPOINTS;

const DEFAULT_BASE: &str = "https://anizm.net/";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/137.0.0.0 Safari/537.36";

/// Errors produced by the Anizm client.
#[derive(Debug, Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Anizm returned HTTP {status}: {message}")]
    Api { status: StatusCode, message: String },

    #[error("Anizm returned an invalid response: {0}")]
    InvalidResponse(String),

    #[error("Anizm credentials are required for this operation")]
    CredentialsRequired,

    #[error("Anizm authentication failed: {0}")]
    Authentication(String),

    #[error("Anizm presented an anti-bot challenge over {version:?} (HTTP {status})")]
    Challenge {
        status: StatusCode,
        version: reqwest::Version,
    },

    #[error("invalid Anizm input: {0}")]
    InvalidInput(String),

    #[error("Anizm page did not contain {0}")]
    MissingPageField(&'static str),

    #[error(transparent)]
    Endpoint(#[from] EndpointError),
}

/// One result from Anizm's public anime search endpoint.
#[derive(Clone, Debug, Serialize)]
pub struct AnimeSearchResult {
    pub info_id: u64,
    pub title: String,
    pub original_title: Option<String>,
    pub english_title: Option<String>,
    pub other_names: Option<String>,
    pub slug: String,
    pub poster: Option<String>,
    pub year: Option<String>,
    pub mal_point: Option<f64>,
    /// Complete production object for fields that Capella does not model.
    pub raw: Value,
}

/// One page from Anizm's public anime search endpoint.
#[derive(Clone, Debug, Serialize)]
pub struct SearchPage {
    pub data: Vec<AnimeSearchResult>,
    pub has_more: bool,
}

/// Numeric value and visible label extracted from a staff `<select>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SelectOption {
    pub id: u64,
    pub label: String,
}

/// Anime and fansub choices currently available to the staff account.
#[derive(Clone, Debug, Serialize)]
pub struct PublishingCatalog {
    pub anime: Vec<SelectOption>,
    pub fansubs: Vec<SelectOption>,
}

/// Unstructured response returned by an Anizm publishing mutation.
#[derive(Clone, Debug, Serialize)]
pub struct MutationResponse {
    pub status: u16,
    pub body: String,
}

/// Result of requesting that Anizm import a MyAnimeList entry.
#[derive(Clone, Debug, Serialize)]
pub struct ImportAnimeResult {
    pub created: bool,
    pub existing_info_id: Option<u64>,
    pub existing_title: Option<String>,
    pub response: String,
}

/// Fields accepted by Anizm's episode-create staff form.
#[derive(Clone, Debug)]
pub struct EpisodeCreate {
    pub anime_id: u64,
    /// Episode numbers may contain a suffix/decimal, so they are strings.
    pub number: String,
    /// One of `Normal`, `Special`, `OVA`, `Movie`, or `Fragman`.
    pub episode_type: String,
    pub hidden: bool,
    pub title_suffix: String,
    pub translator: String,
    pub encoder: String,
    pub fansub_id: u64,
    pub bluray: bool,
}

/// Fields accepted by Anizm's translation/fansub-relation form.
#[derive(Clone, Debug)]
pub struct TranslationCreate {
    pub anime_id: u64,
    pub episode_id: u64,
    pub translator: String,
    pub fansub_id: u64,
    pub encoder: String,
    pub bluray: bool,
}

/// Fields accepted by Anizm's player/video form.
#[derive(Clone, Debug)]
pub struct VideoCreate {
    pub anime_id: u64,
    pub episode_id: u64,
    pub translation_id: u64,
    /// An absolute player URL or iframe markup accepted by the staff page.
    pub embed: String,
    /// Usually omitted by the deployed page. When absent, Capella uses a
    /// hidden `kullad` value if one is present, otherwise an empty value just
    /// as the production jQuery form does.
    pub uploader_identifier: Option<String>,
}

/// Builder for [`AnizmClient`].
#[derive(Default)]
pub struct AnizmClientBuilder {
    credentials: Option<Credentials>,
    base_url: Option<Url>,
}

impl AnizmClientBuilder {
    pub fn credentials(mut self, email: impl Into<String>, password: impl Into<String>) -> Self {
        self.credentials = Some(Credentials {
            email: email.into(),
            password: password.into(),
        });
        self
    }

    /// Override the origin. Primarily useful for an integration-test server.
    pub fn base_url(mut self, base_url: Url) -> Self {
        self.base_url = Some(base_url);
        self
    }

    pub fn build(self) -> Result<AnizmClient, Error> {
        if let Some(credentials) = &self.credentials
            && (credentials.email.trim().is_empty() || credentials.password.is_empty())
        {
            return Err(Error::InvalidInput(
                "Anizm email and password must both be non-empty".to_owned(),
            ));
        }
        let base_url = self
            .base_url
            .unwrap_or_else(|| Url::parse(DEFAULT_BASE).expect("valid Anizm URL"));
        if !matches!(base_url.scheme(), "http" | "https") || base_url.host_str().is_none() {
            return Err(Error::InvalidInput(
                "Anizm base URL must be an absolute HTTP(S) URL".to_owned(),
            ));
        }
        let cookies = Arc::new(Jar::default());
        let http = reqwest::Client::builder()
            // Anizm's edge currently challenges reqwest's rustls handshake,
            // while the system OpenSSL handshake used by browsers/curl works.
            .use_native_tls()
            .cookie_provider(cookies)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .user_agent(BROWSER_USER_AGENT)
            .build()?;
        Ok(AnizmClient {
            inner: Arc::new(Inner {
                http,
                base_url,
                credentials: self.credentials,
                auth: Mutex::new(AuthState::default()),
                public_csrf: Mutex::new(None),
                // FanEkle/VideoEkle selectors retain intermediate state in the
                // Laravel session. Do not interleave two workflows.
                workflow: Mutex::new(()),
            }),
        })
    }
}

/// Cloneable asynchronous Anizm catalog and publishing client.
#[derive(Clone)]
pub struct AnizmClient {
    inner: Arc<Inner>,
}

impl AnizmClient {
    pub fn builder() -> AnizmClientBuilder {
        AnizmClientBuilder::default()
    }

    /// Construct an anonymous search-only client.
    pub fn new() -> Result<Self, Error> {
        Self::builder().build()
    }

    /// Construct a client capable of staff publishing operations.
    pub fn with_credentials(
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::builder().credentials(email, password).build()
    }

    /// Log in now instead of waiting for the first staff operation.
    pub async fn authenticate(&self) -> Result<(), Error> {
        self.ensure_authenticated().await.map(|_| ())
    }

    /// Every HTTP route documented in `ANIZM_API.md`, including the documented
    /// mirrors, presence service, and first-party analytics endpoint.
    pub const fn endpoint_catalog() -> &'static [EndpointSpec] {
        ENDPOINTS
    }

    /// Execute one complete-catalog route with browser cookies, CSRF, and
    /// login behavior selected from its endpoint specification.
    pub async fn request_endpoint(
        &self,
        key: &str,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let endpoint = find_endpoint(ENDPOINTS, key).ok_or_else(|| {
            EndpointError::InvalidInput(format!("unknown Anizm endpoint `{key}`"))
        })?;
        self.execute_endpoint(endpoint, options).await
    }

    /// Search the public catalog using Anizm's detailed search mode.
    pub async fn search(&self, query: &str) -> Result<SearchPage, Error> {
        self.search_page(query, 1).await
    }

    /// Search one one-based page of the public catalog.
    pub async fn search_page(&self, query: &str, page: u32) -> Result<SearchPage, Error> {
        if query.trim().chars().count() < 2 {
            return Err(Error::InvalidInput(
                "search query must contain at least two characters".to_owned(),
            ));
        }
        if page == 0 {
            return Err(Error::InvalidInput(
                "search page must be greater than zero".to_owned(),
            ));
        }
        let mut url = self.url("searchAnime")?;
        let page_string = page.to_string();
        let limit = if page == 1 { "10" } else { "20" };
        url.query_pairs_mut()
            .append_pair("query", query)
            .append_pair("page", &page_string)
            .append_pair("type", "detailed")
            .append_pair("limit", limit)
            .append_pair("priorityField", "info_title")
            .append_pair("orderBy", "info_year")
            .append_pair("orderDirection", "ASC");
        let response = self
            .inner
            .http
            .get(url)
            .header(REFERER, self.inner.base_url.as_str())
            .header("X-Requested-With", "XMLHttpRequest")
            .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
            .send()
            .await?;
        let text = checked_text(response, &[]).await?;
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            Error::InvalidResponse(format!("search did not return valid JSON: {error}"))
        })?;
        parse_search_page(value)
    }

    /// Load the anime and fansub selectors available to the staff account.
    pub async fn publishing_catalog(&self) -> Result<PublishingCatalog, Error> {
        let html = self.authenticated_get("Bolac", "").await?;
        Ok(PublishingCatalog {
            anime: select_options(&html, "select[name=\"aname\"] option, select#aname option")?,
            fansubs: select_options(
                &html,
                "select[name=\"fansubs\"] option, select#fansubs option",
            )?,
        })
    }

    /// Load existing episodes for an anime through the video publishing flow.
    pub async fn episodes_for_anime(&self, anime_id: u64) -> Result<Vec<SelectOption>, Error> {
        validate_id(anime_id, "anime ID")?;
        let _workflow = self.inner.workflow.lock().await;
        let html = self
            .authenticated_form(
                "VideoEkle_js1",
                "VideoEkle",
                &[("aid", anime_id.to_string()), ("is", "bol".to_owned())],
                &[],
            )
            .await?;
        select_options(&html.body, "select#bol option")
    }

    /// Load fansub/translator relation IDs for one existing episode.
    pub async fn translation_relations(
        &self,
        anime_id: u64,
        episode_id: u64,
    ) -> Result<Vec<SelectOption>, Error> {
        validate_id(anime_id, "anime ID")?;
        validate_id(episode_id, "episode ID")?;
        let _workflow = self.inner.workflow.lock().await;
        self.video_episode_stage(anime_id).await?;
        let html = self.video_translation_stage(anime_id, episode_id).await?;
        select_options(&html, "select#cev option")
    }

    /// Import an anime by MyAnimeList/provider ID.
    ///
    /// HTTP 409 is represented as `created = false` with the existing Anizm
    /// information ID instead of being treated as an error.
    pub async fn import_anime(
        &self,
        mal_id: u64,
        turkish_summary: &str,
    ) -> Result<ImportAnimeResult, Error> {
        validate_id(mal_id, "MAL ID")?;
        let summary_len = turkish_summary.trim().chars().count();
        if !(10..=5000).contains(&summary_len) {
            return Err(Error::InvalidInput(
                "Turkish summary must contain 10 to 5000 characters".to_owned(),
            ));
        }
        let response = self
            .authenticated_form(
                "admin/anime/add",
                "SeriEkle",
                &[
                    ("aid", mal_id.to_string()),
                    ("ozet", turkish_summary.to_owned()),
                ],
                &[StatusCode::CONFLICT],
            )
            .await?;
        if response.status == StatusCode::CONFLICT {
            let value: Value = serde_json::from_str(&response.body).map_err(|error| {
                Error::InvalidResponse(format!(
                    "duplicate anime response was invalid JSON: {error}"
                ))
            })?;
            return Ok(ImportAnimeResult {
                created: false,
                existing_info_id: value.get("info_id").and_then(value_u64),
                existing_title: value
                    .get("info_title")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                response: response.body,
            });
        }
        Ok(ImportAnimeResult {
            created: true,
            existing_info_id: None,
            existing_title: None,
            response: response.body,
        })
    }

    /// Create an episode after loading the production episode controls.
    pub async fn add_episode(&self, request: &EpisodeCreate) -> Result<MutationResponse, Error> {
        validate_episode_create(request)?;
        let _workflow = self.inner.workflow.lock().await;
        self.authenticated_form(
            "panel/getEpisodeAddTools",
            "Bolac",
            &[
                ("aid", request.anime_id.to_string()),
                ("is", "bol".to_owned()),
            ],
            &[],
        )
        .await?;
        let fields = vec![
            ("bid", request.number.clone()),
            ("aid", request.anime_id.to_string()),
            ("tur", request.episode_type.clone()),
            ("gizli", bool_number(request.hidden)),
            ("bid2", request.title_suffix.clone()),
            ("cev", request.translator.clone()),
            ("enc", request.encoder.clone()),
            ("fan", request.fansub_id.to_string()),
            ("fanIsBD", bool_number(request.bluray)),
        ];
        self.authenticated_form("panel/addEpisode", "Bolac", &fields, &[])
            .await
            .map(MutationResponse::from)
    }

    /// Add a fansub/translation relation to an existing episode.
    pub async fn add_translation(
        &self,
        request: &TranslationCreate,
    ) -> Result<MutationResponse, Error> {
        validate_translation_create(request)?;
        let _workflow = self.inner.workflow.lock().await;
        self.authenticated_form(
            "FanEkle_js1",
            "FanEkle",
            &[
                ("aid", request.anime_id.to_string()),
                ("is", "bol".to_owned()),
            ],
            &[],
        )
        .await?;
        self.authenticated_form("FanEkle_js1", "FanEkle", &[("is", "type".to_owned())], &[])
            .await?;
        let fields = vec![
            ("bid", request.episode_id.to_string()),
            ("aid", request.anime_id.to_string()),
            ("cev", request.translator.clone()),
            ("fan", request.fansub_id.to_string()),
            ("enc", request.encoder.clone()),
            ("fanIsBD", bool_number(request.bluray)),
        ];
        self.authenticated_form("FanEkle_js2", "FanEkle", &fields, &[])
            .await
            .map(MutationResponse::from)
    }

    /// Add a player/embed to an existing episode translation.
    ///
    /// Capella first reproduces all three selector stages and verifies that the
    /// requested episode and translation relation are offered by the server.
    pub async fn add_video(&self, request: &VideoCreate) -> Result<MutationResponse, Error> {
        validate_video_create(request)?;
        let _workflow = self.inner.workflow.lock().await;
        let episodes = self.video_episode_stage(request.anime_id).await?;
        ensure_option(
            &episodes,
            "select#bol option",
            request.episode_id,
            "episode",
        )?;
        let translations = self
            .video_translation_stage(request.anime_id, request.episode_id)
            .await?;
        ensure_option(
            &translations,
            "select#cev option",
            request.translation_id,
            "translation relation",
        )?;
        let form = self
            .authenticated_form(
                "VideoEkle_js1",
                "VideoEkle",
                &[
                    ("is", "vid".to_owned()),
                    ("aid", request.anime_id.to_string()),
                    ("cev", request.translation_id.to_string()),
                ],
                &[],
            )
            .await?;
        let uploader = request
            .uploader_identifier
            .clone()
            .or_else(|| input_value(&form.body, "kullad"))
            .unwrap_or_default();
        let fields = vec![
            ("bid", request.episode_id.to_string()),
            ("aid", request.anime_id.to_string()),
            ("cev", request.translation_id.to_string()),
            ("ifr", request.embed.clone()),
            ("kullad", uploader),
        ];
        self.authenticated_form("VideoEkle_js2", "VideoEkle", &fields, &[])
            .await
            .map(MutationResponse::from)
    }

    async fn execute_endpoint(
        &self,
        endpoint: &EndpointSpec,
        options: &EndpointOptions,
    ) -> Result<EndpointResponse, Error> {
        let mut effective = options.clone();
        if endpoint.path == "/yetkiliislemleri/engellenen-istekler/{logId}"
            && endpoint.method == crate::http::HttpMethod::Post
        {
            effective
                .form
                .entry("_method".to_owned())
                .or_insert_with(|| Value::String("DELETE".to_owned()));
        }
        let options = &effective;
        let auth = options.auth.unwrap_or(endpoint.auth);
        if matches!(
            auth,
            EndpointAuth::Token
                | EndpointAuth::Gateway
                | EndpointAuth::OptionalUser
                | EndpointAuth::User
        ) {
            return Err(EndpointError::InvalidInput(format!(
                "authentication mode {auth:?} does not apply to Anizm"
            ))
            .into());
        }
        let url = endpoint_url(&self.inner.base_url, endpoint.path, &options.path_params)?;
        if !same_origin(&url, &self.inner.base_url)
            && matches!(
                auth,
                EndpointAuth::Xsrf | EndpointAuth::Session | EndpointAuth::Role
            )
        {
            return Err(EndpointError::InvalidInput(
                "Anizm credentials cannot be sent to a cross-origin endpoint".to_owned(),
            )
            .into());
        }
        let attempts = if matches!(
            auth,
            EndpointAuth::Xsrf | EndpointAuth::Session | EndpointAuth::Role
        ) && !is_legacy_get_mutation(endpoint.path, endpoint.method)
        {
            2
        } else {
            1
        };
        for attempt in 0..attempts {
            let csrf = match auth {
                EndpointAuth::Session | EndpointAuth::Role => {
                    Some(self.ensure_authenticated().await?)
                }
                EndpointAuth::Xsrf => Some(self.ensure_public_csrf().await?),
                _ => None,
            };
            let mut request = self
                .inner
                .http
                .request(endpoint.method.into(), url.clone())
                .header(
                    ACCEPT,
                    match options.response.unwrap_or(endpoint.response) {
                        ResponseHint::Json => "application/json, text/javascript, */*; q=0.01",
                        _ => "text/html,application/json,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                    },
                );
            let referer = self.endpoint_referer(options)?;
            request = request.header(REFERER, &referer);
            if !endpoint.method.is_safe() {
                request = request.header("Origin", origin(&self.inner.base_url));
            }
            if !endpoint.method.is_safe()
                || !matches!(
                    options.response.unwrap_or(endpoint.response),
                    ResponseHint::Text
                )
            {
                request = request.header("X-Requested-With", "XMLHttpRequest");
            }
            if let Some(csrf) = &csrf {
                request = request.header("X-CSRF-TOKEN", csrf);
            }
            let mut request_options = options.clone();
            if let Some(csrf) = &csrf
                && (!request_options.form.is_empty() || !request_options.files.is_empty())
            {
                request_options
                    .form
                    .entry("_token".to_owned())
                    .or_insert_with(|| Value::String(csrf.clone()));
            }
            request = apply_endpoint_options(request, &request_options)?;
            let response = request.send().await?;
            let status = response.status();
            if is_auth_failure(&response) {
                match auth {
                    EndpointAuth::Session | EndpointAuth::Role => self.invalidate_auth().await,
                    EndpointAuth::Xsrf => *self.inner.public_csrf.lock().await = None,
                    _ => {}
                }
                if attempt + 1 < attempts
                    && matches!(
                        auth,
                        EndpointAuth::Xsrf | EndpointAuth::Session | EndpointAuth::Role
                    )
                {
                    continue;
                }
            }
            if endpoint.path == "/girisyap" && endpoint.method.as_str() == "POST" {
                let accepted = status.is_success()
                    || (status.is_redirection()
                        && response
                            .headers()
                            .get(LOCATION)
                            .and_then(|value| value.to_str().ok())
                            .is_some_and(|location| !location.contains("girisyap")));
                if accepted {
                    let mut state = self.inner.auth.lock().await;
                    state.authenticated = true;
                    state.csrf = csrf.clone();
                }
            } else if endpoint.path == "/cikisyap" || endpoint.path == "/logout" {
                self.invalidate_auth().await;
            }
            let mut allowed = options.allow_status.clone();
            if status.is_redirection() {
                allowed.push(status.as_u16());
            }
            return decode_endpoint_response(
                response,
                options.response.unwrap_or(endpoint.response),
                &allowed,
            )
            .await
            .map_err(Error::from);
        }
        unreachable!("Anizm endpoint retry loop always returns")
    }

    fn endpoint_referer(&self, options: &EndpointOptions) -> Result<String, Error> {
        match options.referer.as_deref() {
            Some(value) if value.starts_with("http://") || value.starts_with("https://") => {
                Ok(value.to_owned())
            }
            Some(value) => Ok(self.url(value.trim_start_matches('/'))?.to_string()),
            None => Ok(self.inner.base_url.to_string()),
        }
    }

    async fn ensure_public_csrf(&self) -> Result<String, Error> {
        if let Some(token) = self.inner.public_csrf.lock().await.clone() {
            return Ok(token);
        }
        if let Some(token) = self.inner.auth.lock().await.csrf.clone() {
            return Ok(token);
        }
        let response = self
            .inner
            .http
            .get(self.inner.base_url.clone())
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .send()
            .await?;
        let html = checked_text(response, &[]).await?;
        let token = csrf_token(&html).ok_or(Error::MissingPageField("a public CSRF token"))?;
        *self.inner.public_csrf.lock().await = Some(token.clone());
        Ok(token)
    }

    async fn video_episode_stage(&self, anime_id: u64) -> Result<String, Error> {
        let response = self
            .authenticated_form(
                "VideoEkle_js1",
                "VideoEkle",
                &[("aid", anime_id.to_string()), ("is", "bol".to_owned())],
                &[],
            )
            .await?;
        Ok(response.body)
    }

    async fn video_translation_stage(
        &self,
        anime_id: u64,
        episode_id: u64,
    ) -> Result<String, Error> {
        let response = self
            .authenticated_form(
                "VideoEkle_js1",
                "VideoEkle",
                &[
                    ("bid", episode_id.to_string()),
                    ("is", "cev".to_owned()),
                    ("aid", anime_id.to_string()),
                ],
                &[],
            )
            .await?;
        Ok(response.body)
    }

    async fn ensure_authenticated(&self) -> Result<String, Error> {
        let mut state = self.inner.auth.lock().await;
        if state.authenticated
            && let Some(token) = &state.csrf
        {
            return Ok(token.clone());
        }
        self.login(&mut state).await
    }

    async fn login(&self, state: &mut AuthState) -> Result<String, Error> {
        let credentials = self
            .inner
            .credentials
            .as_ref()
            .ok_or(Error::CredentialsRequired)?;
        let login_url = self.url("girisyap")?;
        let response = self
            .inner
            .http
            .get(login_url.clone())
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .send()
            .await?;
        let login_page = checked_text(response, &[]).await?;
        let csrf = csrf_token(&login_page).ok_or(Error::MissingPageField("a CSRF token"))?;

        let form = multipart::Form::new()
            .text("_token", csrf)
            .text("user_email", credentials.email.clone())
            .text("user_password", credentials.password.clone())
            .text("remember", "1");
        let response = self
            .inner
            .http
            .post(login_url)
            .header(REFERER, self.url("girisyap")?.as_str())
            .header("Origin", origin(&self.inner.base_url))
            .multipart(form)
            .send()
            .await?;
        let status = response.status();
        if !status.is_redirection() && !status.is_success() {
            return Err(api_error(response).await);
        }
        if status.is_redirection()
            && response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|location| location.contains("girisyap"))
        {
            return Err(Error::Authentication(
                "server returned to the login page".to_owned(),
            ));
        }
        if status.is_success() {
            let body = response.text().await?;
            if contains_login_form(&body) {
                return Err(Error::Authentication(
                    "login form was returned after credential submission".to_owned(),
                ));
            }
        }

        let response = self
            .inner
            .http
            .get(self.inner.base_url.clone())
            .header(REFERER, self.url("girisyap")?.as_str())
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .send()
            .await?;
        let home = checked_text(response, &[]).await?;
        if contains_login_form(&home) {
            return Err(Error::Authentication(
                "authenticated home page still contained the login form".to_owned(),
            ));
        }
        let token =
            csrf_token(&home).ok_or(Error::MissingPageField("an authenticated CSRF token"))?;
        state.authenticated = true;
        state.csrf = Some(token.clone());
        Ok(token)
    }

    async fn invalidate_auth(&self) {
        *self.inner.auth.lock().await = AuthState::default();
    }

    async fn authenticated_get(&self, path: &str, referer: &str) -> Result<String, Error> {
        for attempt in 0..2 {
            self.ensure_authenticated().await?;
            let response = self
                .inner
                .http
                .get(self.url(path)?)
                .header(
                    REFERER,
                    self.url(if referer.is_empty() { "" } else { referer })?
                        .as_str(),
                )
                .header(
                    ACCEPT,
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .send()
                .await?;
            if is_auth_failure(&response) && attempt == 0 {
                self.invalidate_auth().await;
                continue;
            }
            return checked_text(response, &[]).await;
        }
        unreachable!("authenticated GET retry loop always returns")
    }

    async fn authenticated_form(
        &self,
        path: &str,
        referer: &str,
        fields: &[(impl AsRef<str>, String)],
        allowed: &[StatusCode],
    ) -> Result<TextResponse, Error> {
        for attempt in 0..2 {
            let csrf = self.ensure_authenticated().await?;
            let mut form = fields
                .iter()
                .map(|(name, value)| (name.as_ref(), value.as_str()))
                .collect::<Vec<_>>();
            form.push(("_token", csrf.as_str()));
            let response = self
                .inner
                .http
                .request(Method::POST, self.url(path)?)
                .header(REFERER, self.url(referer)?.as_str())
                .header("Origin", origin(&self.inner.base_url))
                .header("X-CSRF-TOKEN", csrf.as_str())
                .header("X-Requested-With", "XMLHttpRequest")
                .header(ACCEPT, "text/html, application/json, */*; q=0.01")
                .form(&form)
                .send()
                .await?;
            if is_auth_failure(&response) && attempt == 0 {
                self.invalidate_auth().await;
                continue;
            }
            let status = response.status();
            let body = checked_text(response, allowed).await?;
            return Ok(TextResponse { status, body });
        }
        unreachable!("authenticated form retry loop always returns")
    }

    fn url(&self, path: &str) -> Result<Url, Error> {
        self.inner
            .base_url
            .join(path)
            .map_err(|error| Error::InvalidInput(format!("invalid Anizm path: {error}")))
    }
}

struct Inner {
    http: reqwest::Client,
    base_url: Url,
    credentials: Option<Credentials>,
    auth: Mutex<AuthState>,
    public_csrf: Mutex<Option<String>>,
    workflow: Mutex<()>,
}

struct Credentials {
    email: String,
    password: String,
}

#[derive(Default)]
struct AuthState {
    authenticated: bool,
    csrf: Option<String>,
}

struct TextResponse {
    status: StatusCode,
    body: String,
}

impl From<TextResponse> for MutationResponse {
    fn from(response: TextResponse) -> Self {
        Self {
            status: response.status.as_u16(),
            body: response.body,
        }
    }
}

async fn checked_text(
    response: reqwest::Response,
    allowed: &[StatusCode],
) -> Result<String, Error> {
    let status = response.status();
    let version = response.version();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = response.bytes().await?;
    let body = String::from_utf8_lossy(&bytes).into_owned();
    if looks_like_challenge(status, &body) {
        return Err(Error::Challenge { status, version });
    }
    if !status.is_success() && !allowed.contains(&status) {
        return Err(Error::Api {
            status,
            message: response_message(&body, &content_type),
        });
    }
    Ok(body)
}

async fn api_error(response: reqwest::Response) -> Error {
    let status = response.status();
    let version = response.version();
    match response.text().await {
        Ok(body) if looks_like_challenge(status, &body) => Error::Challenge { status, version },
        Ok(body) => Error::Api {
            status,
            message: response_message(&body, ""),
        },
        Err(error) => Error::Http(error),
    }
}

fn response_message(body: &str, content_type: &str) -> String {
    if content_type.starts_with("application/json")
        && let Ok(value) = serde_json::from_str::<Value>(body)
    {
        let parts = ["message", "error", "code"]
            .iter()
            .filter_map(|name| value.get(*name).and_then(Value::as_str))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        if !parts.is_empty() {
            return parts.join(": ");
        }
    }
    let compact = normalize_text(body);
    if compact.is_empty() {
        "empty response".to_owned()
    } else {
        compact.chars().take(500).collect()
    }
}

fn looks_like_challenge(status: StatusCode, body: &str) -> bool {
    (status == StatusCode::FORBIDDEN || status == StatusCode::SERVICE_UNAVAILABLE)
        && (body.contains("cf-chl-")
            || body.contains("Just a moment")
            || body.contains("ACCESS_DENIED"))
}

fn is_auth_failure(response: &reqwest::Response) -> bool {
    response.status().as_u16() == 419
        || response.status() == StatusCode::UNAUTHORIZED
        || (response.status().is_redirection()
            && response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|location| location.contains("girisyap")))
}

fn is_legacy_get_mutation(path: &str, method: crate::http::HttpMethod) -> bool {
    method == crate::http::HttpMethod::Get
        && (path.ends_with("/takipet") || path.ends_with("/takiptencikar") || path == "/cikisyap")
}

fn origin(url: &Url) -> String {
    let mut origin = format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    origin
}

fn csrf_token(html: &str) -> Option<String> {
    let document = Html::parse_document(html);
    let meta = Selector::parse("meta[name=\"csrf-token\"]").expect("valid selector");
    if let Some(value) = document
        .select(&meta)
        .find_map(|element| element.value().attr("content"))
        .filter(|value| !value.is_empty())
    {
        return Some(value.to_owned());
    }
    let input = Selector::parse("input[name=\"_token\"]").expect("valid selector");
    document
        .select(&input)
        .find_map(|element| element.value().attr("value"))
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn contains_login_form(html: &str) -> bool {
    let document = Html::parse_document(html);
    let selector = Selector::parse("input[name=\"user_password\"]").expect("valid selector");
    document.select(&selector).next().is_some()
}

fn select_options(html: &str, selector: &str) -> Result<Vec<SelectOption>, Error> {
    let document = Html::parse_document(html);
    let selector = Selector::parse(selector)
        .map_err(|error| Error::InvalidResponse(format!("invalid HTML selector: {error:?}")))?;
    Ok(document
        .select(&selector)
        .filter_map(|element| {
            let id = element.value().attr("value")?.trim().parse::<u64>().ok()?;
            if id == 0 {
                return None;
            }
            Some(SelectOption {
                id,
                label: normalize_text(&element.text().collect::<Vec<_>>().join(" ")),
            })
        })
        .collect())
}

fn input_value(html: &str, name: &str) -> Option<String> {
    let document = Html::parse_fragment(html);
    let selector = Selector::parse(&format!("input[name=\"{name}\"]")).ok()?;
    document
        .select(&selector)
        .find_map(|element| element.value().attr("value"))
        .map(str::to_owned)
}

fn ensure_option(html: &str, selector: &str, id: u64, description: &str) -> Result<(), Error> {
    if select_options(html, selector)?
        .iter()
        .any(|item| item.id == id)
    {
        Ok(())
    } else {
        Err(Error::InvalidInput(format!(
            "{description} ID {id} is not available in the selected workflow"
        )))
    }
}

fn parse_search_page(value: Value) -> Result<SearchPage, Error> {
    let data = value.get("data").and_then(Value::as_array).ok_or_else(|| {
        Error::InvalidResponse("search response did not contain `data`".to_owned())
    })?;
    let mut results = Vec::with_capacity(data.len());
    for item in data {
        let info_id = item.get("info_id").and_then(value_u64).ok_or_else(|| {
            Error::InvalidResponse("search item did not contain `info_id`".to_owned())
        })?;
        let title = required_string_field(item, "info_title")?;
        let slug = required_string_field(item, "info_slug")?;
        results.push(AnimeSearchResult {
            info_id,
            title,
            original_title: string_field(item, "info_titleoriginal"),
            english_title: string_field(item, "info_titleenglish"),
            other_names: string_field(item, "info_othernames"),
            slug,
            poster: string_field(item, "info_poster"),
            year: item.get("info_year").and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|v| v.to_string()))
            }),
            mal_point: item.get("info_malpoint").and_then(|value| {
                value
                    .as_f64()
                    .or_else(|| value.as_str().and_then(|number| number.parse().ok()))
            }),
            raw: item.clone(),
        });
    }
    Ok(SearchPage {
        data: results,
        has_more: value
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn required_string_field(value: &Value, name: &'static str) -> Result<String, Error> {
    string_field(value, name)
        .ok_or_else(|| Error::InvalidResponse(format!("search item did not contain `{name}`")))
}

fn string_field(value: &Value, name: &str) -> Option<String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn value_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .or_else(|| value.as_str().and_then(|number| number.parse().ok()))
}

fn normalize_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bool_number(value: bool) -> String {
    if value { "1" } else { "0" }.to_owned()
}

fn validate_id(value: u64, name: &str) -> Result<(), Error> {
    if value == 0 {
        Err(Error::InvalidInput(format!(
            "{name} must be greater than zero"
        )))
    } else {
        Ok(())
    }
}

fn validate_nonempty(value: &str, name: &str) -> Result<(), Error> {
    if value.trim().is_empty() {
        Err(Error::InvalidInput(format!("{name} cannot be empty")))
    } else {
        Ok(())
    }
}

fn validate_episode_create(request: &EpisodeCreate) -> Result<(), Error> {
    validate_id(request.anime_id, "anime ID")?;
    validate_id(request.fansub_id, "fansub ID")?;
    validate_nonempty(&request.number, "episode number")?;
    if !matches!(
        request.episode_type.as_str(),
        "Normal" | "Special" | "OVA" | "Movie" | "Fragman"
    ) {
        return Err(Error::InvalidInput(
            "episode type must be Normal, Special, OVA, Movie, or Fragman".to_owned(),
        ));
    }
    validate_nonempty(&request.translator, "translator")?;
    validate_nonempty(&request.encoder, "encoder")
}

fn validate_translation_create(request: &TranslationCreate) -> Result<(), Error> {
    validate_id(request.anime_id, "anime ID")?;
    validate_id(request.episode_id, "episode ID")?;
    validate_id(request.fansub_id, "fansub ID")?;
    validate_nonempty(&request.translator, "translator")?;
    validate_nonempty(&request.encoder, "encoder")
}

fn validate_video_create(request: &VideoCreate) -> Result<(), Error> {
    validate_id(request.anime_id, "anime ID")?;
    validate_id(request.episode_id, "episode ID")?;
    validate_id(request.translation_id, "translation relation ID")?;
    validate_nonempty(&request.embed, "player URL or iframe")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn complete_endpoint_catalog_is_unique() {
        assert_eq!(ENDPOINTS.len(), 106);
        let keys = ENDPOINTS
            .iter()
            .map(|endpoint| endpoint.key)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(keys.len(), ENDPOINTS.len());
        assert!(keys.contains("GET /searchAnime"));
        assert!(keys.contains("POST /comments"));
        assert!(keys.contains("POST /VideoEkle_js2"));
    }

    #[test]
    fn extracts_csrf_from_meta_or_input() {
        assert_eq!(
            csrf_token(r#"<meta name="csrf-token" content="meta-token">"#).as_deref(),
            Some("meta-token")
        );
        assert_eq!(
            csrf_token(r#"<input type="hidden" name="_token" value="input-token">"#).as_deref(),
            Some("input-token")
        );
    }

    #[test]
    fn parses_numeric_options_and_ignores_placeholder() {
        let html = r#"
            <select id="bol">
              <option value="0">Choose</option>
              <option value="57948"> Episode 1 </option>
              <option value="57949">Episode   2</option>
            </select>
        "#;
        assert_eq!(
            select_options(html, "select#bol option").unwrap(),
            vec![
                SelectOption {
                    id: 57948,
                    label: "Episode 1".to_owned()
                },
                SelectOption {
                    id: 57949,
                    label: "Episode 2".to_owned()
                },
            ]
        );
    }

    #[test]
    fn parses_verified_search_shape() {
        let page = parse_search_page(json!({
            "data": [{
                "info_id": 187,
                "info_title": "Naruto",
                "info_titleoriginal": "Naruto",
                "info_slug": "naruto",
                "info_year": "2002",
                "info_malpoint": 8
            }],
            "has_more": true
        }))
        .unwrap();
        assert_eq!(page.data[0].info_id, 187);
        assert_eq!(page.data[0].year.as_deref(), Some("2002"));
        assert_eq!(page.data[0].mal_point, Some(8.0));
        assert!(page.has_more);
    }

    #[test]
    fn validates_episode_types_before_mutation() {
        let request = EpisodeCreate {
            anime_id: 1,
            number: "1".to_owned(),
            episode_type: "invalid".to_owned(),
            hidden: false,
            title_suffix: String::new(),
            translator: "Translator".to_owned(),
            encoder: "Encoder".to_owned(),
            fansub_id: 2,
            bluray: false,
        };
        assert!(matches!(
            validate_episode_create(&request),
            Err(Error::InvalidInput(_))
        ));
    }
}
