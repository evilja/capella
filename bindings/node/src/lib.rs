use capella::{
    animecix::{
        AnimeciXClient, ApiResponse as AnimeciXApiResponse, MediaType as AnimeciXMediaType,
        SearchHit as AnimeciXSearchHit, TmdbImportResult as AnimeciXTmdbImportResult,
        TranslatorTemplate as AnimeciXTranslatorTemplate, VideoPayload as AnimeciXVideoPayload,
        VideoTitle as AnimeciXVideoTitle,
    },
    anizm::{
        AnimeSearchResult as AnizmAnimeSearchResult, AnizmClient,
        EpisodeCreate as AnizmEpisodeCreate, ImportAnimeResult as AnizmImportAnimeResult,
        MutationResponse as AnizmMutationResponse, PublishingCatalog as AnizmPublishingCatalog,
        SearchPage as AnizmSearchPage, SelectOption as AnizmSelectOption,
        TranslationCreate as AnizmTranslationCreate, VideoCreate as AnizmVideoCreate,
    },
    openanime::{
        Anime, AnimeSearchResult, EpisodeSource, Fansub, FansubUpdate, OpenAnimeClient, Player,
        PlayerProvider,
    },
};
use napi::{Error, Result};
use napi_derive::napi;

#[napi(object)]
pub struct JsEndpointSpec {
    pub key: String,
    pub method: String,
    pub path: String,
    pub auth: String,
    pub request: String,
    pub response: String,
    pub description: String,
}

/// Generic live event transport shared by the three native bindings.
#[napi(js_name = "RealtimeConnection")]
pub struct JsRealtimeConnection {
    inner: capella::realtime::Connection,
}

#[napi]
impl JsRealtimeConnection {
    #[napi(getter)]
    pub fn transport(&self) -> String {
        enum_name(self.inner.transport())
    }

    /// Return one event as JSON. `undefined` means timeout or clean close.
    #[napi]
    pub async fn next(&self, timeout_ms: Option<u32>) -> Result<Option<String>> {
        let event = if let Some(timeout_ms) = timeout_ms {
            self.inner
                .next_timeout(std::time::Duration::from_millis(timeout_ms as u64))
                .await
        } else {
            self.inner.next().await
        };
        event
            .map(|event| serde_json::to_string(&event).map_err(binding_error))
            .transpose()
    }

    /// Emit a Socket.IO event. `argsJson` must be a JSON array of positional
    /// arguments, or one non-array value for a single argument.
    #[napi]
    pub async fn emit(&self, event: String, args_json: Option<String>) -> Result<()> {
        let args = json_args(args_json.as_deref())?;
        self.inner.emit(&event, &args).await.map_err(binding_error)
    }

    #[napi]
    pub async fn send_json(&self, value_json: String) -> Result<()> {
        let value = serde_json::from_str(&value_json)
            .map_err(|error| Error::from_reason(format!("invalid JSON: {error}")))?;
        self.inner.send_json(&value).await.map_err(binding_error)
    }

    #[napi]
    pub async fn send_text(&self, text: String) -> Result<()> {
        self.inner.send_text(text).await.map_err(binding_error)
    }

    #[napi]
    pub async fn send_binary_base64(&self, data_base64: String) -> Result<()> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_base64)
            .map_err(|error| Error::from_reason(format!("invalid Base64: {error}")))?;
        self.inner.send_binary(bytes).await.map_err(binding_error)
    }

    #[napi]
    pub async fn close(&self) -> Result<()> {
        self.inner.close().await.map_err(binding_error)
    }
}

#[napi(object)]
pub struct JsAnime {
    pub id: Option<String>,
    pub slug: String,
    pub mal_id: Option<u32>,
    pub english: Option<String>,
    pub turkish: Option<String>,
    pub japanese: Option<String>,
    pub romaji: Option<String>,
    pub media_type: Option<String>,
    pub number_of_episodes: Option<u32>,
    pub raw_json: String,
}

#[napi(object)]
pub struct JsAnimeSearchResult {
    pub id: Option<String>,
    pub slug: String,
    pub english: Option<String>,
    pub turkish: Option<String>,
    pub romaji: Option<String>,
}

#[napi(object)]
pub struct JsFansub {
    pub id: Option<String>,
    pub name: String,
    pub secure_name: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub raw_json: String,
}

#[napi(object)]
pub struct JsFansubUpdate {
    pub name: Option<String>,
    pub about: Option<String>,
    pub website: Option<String>,
    pub discord: Option<String>,
}

#[napi(object)]
pub struct JsEpisodeSource {
    pub fansub_secure_name: String,
    pub contributors: Option<String>,
    pub player_number: u32,
    pub url: String,
    pub extra_json: Option<String>,
}

#[napi(object)]
pub struct JsPublishedEpisode {
    pub anime: JsAnime,
    pub response_json: Option<String>,
}

#[napi(object)]
pub struct JsAnimeciXSearchHit {
    pub acix_id: i32,
    pub mal_id: Option<i32>,
    pub tmdb_id: Option<i32>,
    pub name: String,
    pub raw_json: String,
}

#[napi(object)]
pub struct JsAnimeciXTranslatorTemplate {
    pub id: i32,
    pub mongo_id: Option<String>,
    pub name: String,
    pub translator: String,
    pub translator_url: Option<String>,
    pub discord: Option<String>,
    pub is_general: Option<bool>,
    pub raw_json: String,
    pub display_name: String,
}

#[napi(object)]
pub struct JsAnimeciXApiResponse {
    pub status: u32,
    pub body_json: String,
}

#[napi(object)]
pub struct JsAnimeciXTmdbImportResult {
    pub status: u32,
    pub acix_id: Option<i32>,
    pub body_json: String,
}

#[napi(object)]
pub struct JsAnimeciXVideoTitle {
    pub name: String,
    pub poster: Option<String>,
}

#[napi(object)]
pub struct JsAnimeciXVideoPayload {
    pub name: Option<String>,
    pub extra: String,
    pub thumbnail: Option<String>,
    pub url: String,
    pub template: i32,
    pub title_id: i32,
    pub season_num: Option<i32>,
    pub episode_num: Option<i32>,
    pub quality: Option<String>,
    pub language: Option<String>,
    pub category: Option<String>,
    pub order: Option<i32>,
    pub machine_translate: Option<bool>,
    pub hardcode: Option<bool>,
    pub title: Option<JsAnimeciXVideoTitle>,
}

#[napi(js_name = "AnimeciXClient")]
pub struct JsAnimeciXClient {
    inner: AnimeciXClient,
}

#[napi]
impl JsAnimeciXClient {
    #[napi(constructor)]
    pub fn new(
        bearer_token: String,
        email: Option<String>,
        password: Option<String>,
    ) -> Result<Self> {
        let inner = match (email, password, bearer_token.trim().is_empty()) {
            (None, None, true) => AnimeciXClient::anonymous(),
            (None, None, false) => AnimeciXClient::new(bearer_token),
            (Some(email), Some(password), true) => {
                AnimeciXClient::with_web_credentials(email, password)
            }
            (Some(email), Some(password), false) => {
                AnimeciXClient::with_credentials(bearer_token, email, password)
            }
            _ => {
                return Err(Error::from_reason(
                    "email and password must either both be supplied or both be omitted",
                ));
            }
        }
        .map_err(binding_error)?;
        Ok(Self { inner })
    }

    #[napi]
    pub async fn authenticate(&self) -> Result<()> {
        self.inner.authenticate().await.map_err(binding_error)
    }

    /// Complete `ACIX_API.md` route catalog.
    #[napi]
    pub fn endpoints(&self) -> Vec<JsEndpointSpec> {
        AnimeciXClient::endpoint_catalog()
            .iter()
            .map(endpoint_spec)
            .collect()
    }

    /// Execute any catalog route. Options are the camelCase JSON form of
    /// `capella::EndpointOptions`.
    #[napi]
    pub async fn request(&self, endpoint: String, options_json: Option<String>) -> Result<String> {
        let options = endpoint_options(options_json.as_deref())?;
        self.inner
            .request_endpoint(&endpoint, &options)
            .await
            .and_then(|response| {
                serde_json::to_string(&response)
                    .map_err(|error| capella::animecix::Error::InvalidResponse(error.to_string()))
            })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn live_gateway(&self) -> Result<JsRealtimeConnection> {
        self.inner
            .live_gateway()
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn join_live(
        &self,
        event_id: String,
        translator_id: String,
    ) -> Result<JsRealtimeConnection> {
        self.inner
            .join_live(json_scalar(&event_id), json_scalar(&translator_id))
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn search(
        &self,
        query: String,
        limit: Option<u32>,
    ) -> Result<Vec<JsAnimeciXSearchHit>> {
        self.inner
            .search(&query, limit.unwrap_or(20))
            .await
            .map(|items| items.into_iter().map(animecix_search_hit).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn resolve_mal_id(
        &self,
        query: String,
        mal_id: i32,
    ) -> Result<Option<JsAnimeciXSearchHit>> {
        self.inner
            .resolve_mal_id(&query, mal_id as i64)
            .await
            .map(|hit| hit.map(animecix_search_hit))
            .map_err(binding_error)
    }

    #[napi]
    pub async fn translators(&self) -> Result<Vec<JsAnimeciXTranslatorTemplate>> {
        self.inner
            .translators()
            .await
            .map(|items| items.into_iter().map(animecix_translator).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn import_tmdb(
        &self,
        tmdb_id: String,
        media_type: String,
    ) -> Result<JsAnimeciXTmdbImportResult> {
        let media_type = AnimeciXMediaType::parse(&media_type).map_err(binding_error)?;
        self.inner
            .import_tmdb(&tmdb_id, media_type)
            .await
            .map(animecix_tmdb_result)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn publish_multishare(
        &self,
        payload: JsAnimeciXVideoPayload,
    ) -> Result<JsAnimeciXApiResponse> {
        let payload = animecix_video_payload(payload);
        self.inner
            .publish_multishare(&payload)
            .await
            .map(animecix_api_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn publish_multiple(
        &self,
        payload: JsAnimeciXVideoPayload,
        links: Vec<String>,
    ) -> Result<JsAnimeciXApiResponse> {
        let payload = animecix_video_payload(payload);
        self.inner
            .publish_multiple(&payload, &links)
            .await
            .map(animecix_api_response)
            .map_err(binding_error)
    }
}

#[napi(object)]
pub struct JsAnizmAnimeSearchResult {
    pub info_id: u32,
    pub title: String,
    pub original_title: Option<String>,
    pub english_title: Option<String>,
    pub other_names: Option<String>,
    pub slug: String,
    pub poster: Option<String>,
    pub year: Option<String>,
    pub mal_point: Option<f64>,
    pub raw_json: String,
}

#[napi(object)]
pub struct JsAnizmSearchPage {
    pub data: Vec<JsAnizmAnimeSearchResult>,
    pub has_more: bool,
}

#[napi(object)]
pub struct JsAnizmSelectOption {
    pub id: u32,
    pub label: String,
}

#[napi(object)]
pub struct JsAnizmPublishingCatalog {
    pub anime: Vec<JsAnizmSelectOption>,
    pub fansubs: Vec<JsAnizmSelectOption>,
}

#[napi(object)]
pub struct JsAnizmImportAnimeResult {
    pub created: bool,
    pub existing_info_id: Option<u32>,
    pub existing_title: Option<String>,
    pub response: String,
}

#[napi(object)]
pub struct JsAnizmMutationResponse {
    pub status: u32,
    pub body: String,
}

#[napi(object)]
pub struct JsAnizmEpisodeCreate {
    pub anime_id: u32,
    pub number: String,
    pub episode_type: String,
    pub hidden: bool,
    pub title_suffix: String,
    pub translator: String,
    pub encoder: String,
    pub fansub_id: u32,
    pub bluray: bool,
}

#[napi(object)]
pub struct JsAnizmTranslationCreate {
    pub anime_id: u32,
    pub episode_id: u32,
    pub translator: String,
    pub fansub_id: u32,
    pub encoder: String,
    pub bluray: bool,
}

#[napi(object)]
pub struct JsAnizmVideoCreate {
    pub anime_id: u32,
    pub episode_id: u32,
    pub translation_id: u32,
    pub embed: String,
    pub uploader_identifier: Option<String>,
}

#[napi(js_name = "AnizmClient")]
pub struct JsAnizmClient {
    inner: AnizmClient,
}

#[napi]
impl JsAnizmClient {
    #[napi(constructor)]
    pub fn new(email: Option<String>, password: Option<String>) -> Result<Self> {
        let inner = match (email, password) {
            (None, None) => AnizmClient::new(),
            (Some(email), Some(password)) => AnizmClient::with_credentials(email, password),
            _ => {
                return Err(Error::from_reason(
                    "email and password must either both be supplied or both be omitted",
                ));
            }
        }
        .map_err(binding_error)?;
        Ok(Self { inner })
    }

    #[napi]
    pub async fn authenticate(&self) -> Result<()> {
        self.inner.authenticate().await.map_err(binding_error)
    }

    #[napi]
    pub fn endpoints(&self) -> Vec<JsEndpointSpec> {
        AnizmClient::endpoint_catalog()
            .iter()
            .map(endpoint_spec)
            .collect()
    }

    #[napi]
    pub async fn request(&self, endpoint: String, options_json: Option<String>) -> Result<String> {
        let options = endpoint_options(options_json.as_deref())?;
        let response = self
            .inner
            .request_endpoint(&endpoint, &options)
            .await
            .map_err(binding_error)?;
        serde_json::to_string(&response).map_err(binding_error)
    }

    #[napi]
    pub async fn search(&self, query: String, page: Option<u32>) -> Result<JsAnizmSearchPage> {
        self.inner
            .search_page(&query, page.unwrap_or(1))
            .await
            .map(anizm_search_page)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn publishing_catalog(&self) -> Result<JsAnizmPublishingCatalog> {
        self.inner
            .publishing_catalog()
            .await
            .map(anizm_catalog)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn episodes_for_anime(&self, anime_id: u32) -> Result<Vec<JsAnizmSelectOption>> {
        self.inner
            .episodes_for_anime(anime_id as u64)
            .await
            .map(|items| items.into_iter().map(anizm_option).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn translation_relations(
        &self,
        anime_id: u32,
        episode_id: u32,
    ) -> Result<Vec<JsAnizmSelectOption>> {
        self.inner
            .translation_relations(anime_id as u64, episode_id as u64)
            .await
            .map(|items| items.into_iter().map(anizm_option).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn import_anime(
        &self,
        mal_id: u32,
        turkish_summary: String,
    ) -> Result<JsAnizmImportAnimeResult> {
        self.inner
            .import_anime(mal_id as u64, &turkish_summary)
            .await
            .map(anizm_import_result)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn add_episode(
        &self,
        request: JsAnizmEpisodeCreate,
    ) -> Result<JsAnizmMutationResponse> {
        self.inner
            .add_episode(&AnizmEpisodeCreate {
                anime_id: request.anime_id as u64,
                number: request.number,
                episode_type: request.episode_type,
                hidden: request.hidden,
                title_suffix: request.title_suffix,
                translator: request.translator,
                encoder: request.encoder,
                fansub_id: request.fansub_id as u64,
                bluray: request.bluray,
            })
            .await
            .map(anizm_mutation_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn add_translation(
        &self,
        request: JsAnizmTranslationCreate,
    ) -> Result<JsAnizmMutationResponse> {
        self.inner
            .add_translation(&AnizmTranslationCreate {
                anime_id: request.anime_id as u64,
                episode_id: request.episode_id as u64,
                translator: request.translator,
                fansub_id: request.fansub_id as u64,
                encoder: request.encoder,
                bluray: request.bluray,
            })
            .await
            .map(anizm_mutation_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn add_video(&self, request: JsAnizmVideoCreate) -> Result<JsAnizmMutationResponse> {
        self.inner
            .add_video(&AnizmVideoCreate {
                anime_id: request.anime_id as u64,
                episode_id: request.episode_id as u64,
                translation_id: request.translation_id as u64,
                embed: request.embed,
                uploader_identifier: request.uploader_identifier,
            })
            .await
            .map(anizm_mutation_response)
            .map_err(binding_error)
    }
}

#[napi(js_name = "OpenAnimeClient")]
pub struct JsOpenAnimeClient {
    inner: OpenAnimeClient,
}

#[napi]
impl JsOpenAnimeClient {
    #[napi(constructor)]
    pub fn new(email: Option<String>, password: Option<String>) -> Result<Self> {
        let inner = match (email, password) {
            (None, None) => OpenAnimeClient::new(),
            (Some(email), Some(password)) => OpenAnimeClient::with_credentials(email, password),
            _ => {
                return Err(Error::from_reason(
                    "email and password must either both be supplied or both be omitted",
                ));
            }
        }
        .map_err(binding_error)?;
        Ok(Self { inner })
    }

    #[napi]
    pub async fn authenticate(&self) -> Result<()> {
        self.inner.authenticate().await.map_err(binding_error)
    }

    #[napi]
    pub fn endpoints(&self) -> Vec<JsEndpointSpec> {
        OpenAnimeClient::endpoint_catalog()
            .iter()
            .map(endpoint_spec)
            .collect()
    }

    #[napi]
    pub async fn request(&self, endpoint: String, options_json: Option<String>) -> Result<String> {
        let options = endpoint_options(options_json.as_deref())?;
        let response = self
            .inner
            .request_endpoint(&endpoint, &options)
            .await
            .map_err(binding_error)?;
        serde_json::to_string(&response).map_err(binding_error)
    }

    #[napi]
    pub async fn stream_endpoint(
        &self,
        endpoint: String,
        options_json: Option<String>,
    ) -> Result<JsRealtimeConnection> {
        let options = endpoint_options(options_json.as_deref())?;
        self.inner
            .stream_endpoint(&endpoint, &options)
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn latest_episode_gateway(&self) -> Result<JsRealtimeConnection> {
        self.inner
            .latest_episode_gateway()
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn watch_together(&self) -> Result<JsRealtimeConnection> {
        self.inner
            .watch_together()
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn create_watch_together(
        &self,
        anime_json: String,
        timestamp: f64,
    ) -> Result<JsRealtimeConnection> {
        let anime = serde_json::from_str(&anime_json)
            .map_err(|error| Error::from_reason(format!("invalid animeJson: {error}")))?;
        self.inner
            .create_watch_together(anime, timestamp)
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn join_watch_together(
        &self,
        room_code: String,
        password: Option<String>,
        anime_json: String,
        timestamp: f64,
    ) -> Result<JsRealtimeConnection> {
        let anime = serde_json::from_str(&anime_json)
            .map_err(|error| Error::from_reason(format!("invalid animeJson: {error}")))?;
        self.inner
            .join_watch_together(&room_code, password.as_deref(), anime, timestamp)
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn notification_stream(&self) -> Result<JsRealtimeConnection> {
        self.inner
            .notification_stream()
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn ai_search_stream(
        &self,
        query: String,
        mode: String,
        challenge_token: Option<String>,
    ) -> Result<JsRealtimeConnection> {
        self.inner
            .ai_search_stream(&query, &mode, challenge_token.as_deref())
            .await
            .map(|inner| JsRealtimeConnection { inner })
            .map_err(binding_error)
    }

    #[napi]
    pub async fn search(&self, query: String) -> Result<Vec<JsAnimeSearchResult>> {
        self.inner
            .search(&query)
            .await
            .map(|items| items.into_iter().map(search_result).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn anime(&self, slug: String) -> Result<JsAnime> {
        self.inner
            .anime(&slug)
            .await
            .map(anime_result)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn public_fansubs(&self) -> Result<Vec<JsFansub>> {
        self.inner
            .public_fansubs()
            .await
            .map(|items| items.into_iter().map(fansub_result).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn available_fansubs(&self) -> Result<Vec<JsFansub>> {
        self.inner
            .available_fansubs()
            .await
            .map(|items| items.into_iter().map(fansub_result).collect())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn current_user(&self) -> Result<String> {
        self.inner
            .current_user()
            .await
            .map(|value| value.to_string())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn fansub(&self, id_or_secure_name: String) -> Result<JsFansub> {
        self.inner
            .fansub(&id_or_secure_name)
            .await
            .map(fansub_result)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn create_fansub(&self, name: String) -> Result<Option<String>> {
        self.inner
            .create_fansub(&name)
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn update_fansub(
        &self,
        id_or_secure_name: String,
        update: JsFansubUpdate,
    ) -> Result<Option<String>> {
        self.inner
            .update_fansub(
                &id_or_secure_name,
                &FansubUpdate {
                    name: update.name,
                    about: update.about,
                    website: update.website,
                    discord: update.discord,
                },
            )
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn fansub_members(&self, fansub_id: String) -> Result<String> {
        self.inner
            .fansub_members(&fansub_id)
            .await
            .map(|value| value.to_string())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn add_fansub_member(
        &self,
        fansub_id: String,
        username_or_user_id: String,
    ) -> Result<Option<String>> {
        self.inner
            .add_fansub_member(&fansub_id, &username_or_user_id)
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn update_fansub_member_role(
        &self,
        fansub_id: String,
        user_id: String,
        role: String,
    ) -> Result<Option<String>> {
        self.inner
            .update_fansub_member_role(&fansub_id, &user_id, &role)
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn remove_fansub_member(
        &self,
        fansub_id: String,
        user_id: String,
    ) -> Result<Option<String>> {
        self.inner
            .remove_fansub_member(&fansub_id, &user_id)
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn season(&self, slug: String, season: u32) -> Result<String> {
        self.inner
            .season(&slug, season)
            .await
            .map(|value| value.to_string())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn episode(
        &self,
        slug: String,
        season: u32,
        episode: u32,
        fansub_id: Option<String>,
    ) -> Result<String> {
        self.inner
            .episode(&slug, season, episode, fansub_id.as_deref())
            .await
            .map(|value| value.to_string())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn resolve_mal_id(&self, mal_id: u32, title: Option<String>) -> Result<JsAnime> {
        let anime = if let Some(title) = title {
            self.inner
                .resolve_mal_id_with_title(mal_id as u64, &title)
                .await
        } else {
            self.inner.resolve_mal_id(mal_id as u64).await
        };
        anime.map(anime_result).map_err(binding_error)
    }

    #[napi]
    pub async fn publish_episode(
        &self,
        slug: String,
        season: u32,
        episode: u32,
        source: JsEpisodeSource,
    ) -> Result<Option<String>> {
        let source = episode_source(source)?;
        self.inner
            .publish_episode(&slug, season, episode, &source)
            .await
            .map(|response| response.map(|value| value.to_string()))
            .map_err(binding_error)
    }

    #[napi]
    pub async fn delete_episode_source(
        &self,
        slug: String,
        season: u32,
        episode: u32,
        fansub_secure_name: String,
        resolution: Option<u16>,
    ) -> Result<Option<String>> {
        self.inner
            .delete_episode_source(&slug, season, episode, &fansub_secure_name, resolution)
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn upload_ass_subtitle(
        &self,
        slug: String,
        season: u32,
        episode: u32,
        fansub_secure_name: String,
        content: String,
        contributors: Option<String>,
    ) -> Result<Option<String>> {
        self.inner
            .upload_ass_subtitle(
                &slug,
                season,
                episode,
                &fansub_secure_name,
                &content,
                contributors.as_deref(),
            )
            .await
            .map(json_response)
            .map_err(binding_error)
    }

    #[napi]
    pub async fn ass_subtitle(
        &self,
        slug: String,
        season: u32,
        episode: u32,
        fansub_secure_name: String,
    ) -> Result<String> {
        self.inner
            .ass_subtitle(&slug, season, episode, &fansub_secure_name)
            .await
            .map(|value| value.to_string())
            .map_err(binding_error)
    }

    #[napi]
    pub async fn publish_episode_by_mal_id(
        &self,
        mal_id: u32,
        title: Option<String>,
        season: u32,
        episode: u32,
        source: JsEpisodeSource,
    ) -> Result<JsPublishedEpisode> {
        let source = episode_source(source)?;
        let published = if let Some(title) = title {
            self.inner
                .publish_episode_by_mal_id_with_title(
                    mal_id as u64,
                    &title,
                    season,
                    episode,
                    &source,
                )
                .await
        } else {
            self.inner
                .publish_episode_by_mal_id(mal_id as u64, season, episode, &source)
                .await
        }
        .map_err(binding_error)?;
        Ok(JsPublishedEpisode {
            anime: anime_result(published.anime),
            response_json: published.response.map(|value| value.to_string()),
        })
    }
}

#[napi]
pub fn gateway_token(session_id: String) -> Result<String> {
    capella::vanp::gateway_token(&session_id).map_err(binding_error)
}

#[napi]
pub fn detect_player_provider(url: String) -> Option<u32> {
    PlayerProvider::from_url(&url).map(|provider| provider.number() as u32)
}

fn episode_source(source: JsEpisodeSource) -> Result<EpisodeSource> {
    let player_number = u8::try_from(source.player_number)
        .map_err(|_| Error::from_reason("playerNumber must be in 1..=11"))?;
    let mut player =
        Player::new(PlayerProvider::Adapter(player_number), source.url).map_err(binding_error)?;
    if let Some(extra) = source.extra_json {
        let extra = serde_json::from_str(&extra)
            .map_err(|error| Error::from_reason(format!("invalid extraJson: {error}")))?;
        player = player.with_extra(extra);
    }
    let mut result =
        EpisodeSource::new(source.fansub_secure_name, player).map_err(binding_error)?;
    if let Some(contributors) = source.contributors {
        result = result.contributors(contributors);
    }
    Ok(result)
}

fn anime_result(anime: Anime) -> JsAnime {
    JsAnime {
        id: anime.id,
        slug: anime.slug,
        mal_id: anime.mal_id.and_then(|value| u32::try_from(value).ok()),
        english: anime.english,
        turkish: anime.turkish,
        japanese: anime.japanese,
        romaji: anime.romaji,
        media_type: anime.media_type,
        number_of_episodes: anime.number_of_episodes,
        raw_json: anime.raw.to_string(),
    }
}

fn search_result(anime: AnimeSearchResult) -> JsAnimeSearchResult {
    JsAnimeSearchResult {
        id: anime.id,
        slug: anime.slug,
        english: anime.english,
        turkish: anime.turkish,
        romaji: anime.romaji,
    }
}

fn fansub_result(fansub: Fansub) -> JsFansub {
    JsFansub {
        id: fansub.id,
        name: fansub.name,
        secure_name: fansub.secure_name,
        avatar: fansub.avatar,
        banner: fansub.banner,
        raw_json: fansub.raw.to_string(),
    }
}

fn json_response(value: Option<serde_json::Value>) -> Option<String> {
    value.map(|value| value.to_string())
}

fn animecix_search_hit(hit: AnimeciXSearchHit) -> JsAnimeciXSearchHit {
    JsAnimeciXSearchHit {
        acix_id: hit.acix_id as i32,
        mal_id: hit.mal_id.map(|id| id as i32),
        tmdb_id: hit.tmdb_id.map(|id| id as i32),
        name: hit.name,
        raw_json: hit.raw.to_string(),
    }
}

fn animecix_translator(template: AnimeciXTranslatorTemplate) -> JsAnimeciXTranslatorTemplate {
    let display_name = template.display_name();
    JsAnimeciXTranslatorTemplate {
        id: template.id as i32,
        mongo_id: template.mongo_id,
        name: template.name,
        translator: template.translator,
        translator_url: template.translator_url,
        discord: template.discord,
        is_general: template.is_general,
        raw_json: template.raw.to_string(),
        display_name,
    }
}

fn animecix_api_response(response: AnimeciXApiResponse) -> JsAnimeciXApiResponse {
    JsAnimeciXApiResponse {
        status: response.status as u32,
        body_json: response.body.to_string(),
    }
}

fn animecix_tmdb_result(result: AnimeciXTmdbImportResult) -> JsAnimeciXTmdbImportResult {
    JsAnimeciXTmdbImportResult {
        status: result.status as u32,
        acix_id: result.acix_id.map(|id| id as i32),
        body_json: result.body.to_string(),
    }
}

fn animecix_video_payload(payload: JsAnimeciXVideoPayload) -> AnimeciXVideoPayload {
    AnimeciXVideoPayload {
        name: payload.name,
        extra: payload.extra,
        thumbnail: payload.thumbnail,
        url: payload.url,
        template: payload.template as i64,
        title_id: payload.title_id as i64,
        season_num: payload.season_num.map(i64::from),
        episode_num: payload.episode_num.map(i64::from),
        quality: payload.quality.unwrap_or_else(|| "regular".to_owned()),
        language: payload.language.unwrap_or_else(|| "tr".to_owned()),
        category: payload.category.unwrap_or_else(|| "full".to_owned()),
        order: payload.order.map(i64::from).unwrap_or(0),
        machine_translate: payload.machine_translate.unwrap_or(false),
        hardcode: payload.hardcode.unwrap_or(false),
        title: payload.title.map(|title| AnimeciXVideoTitle {
            name: title.name,
            poster: title.poster,
        }),
    }
}

fn anizm_search_page(page: AnizmSearchPage) -> JsAnizmSearchPage {
    JsAnizmSearchPage {
        data: page.data.into_iter().map(anizm_search_result).collect(),
        has_more: page.has_more,
    }
}

fn anizm_search_result(item: AnizmAnimeSearchResult) -> JsAnizmAnimeSearchResult {
    JsAnizmAnimeSearchResult {
        info_id: item.info_id as u32,
        title: item.title,
        original_title: item.original_title,
        english_title: item.english_title,
        other_names: item.other_names,
        slug: item.slug,
        poster: item.poster,
        year: item.year,
        mal_point: item.mal_point,
        raw_json: item.raw.to_string(),
    }
}

fn anizm_option(item: AnizmSelectOption) -> JsAnizmSelectOption {
    JsAnizmSelectOption {
        id: item.id as u32,
        label: item.label,
    }
}

fn anizm_catalog(catalog: AnizmPublishingCatalog) -> JsAnizmPublishingCatalog {
    JsAnizmPublishingCatalog {
        anime: catalog.anime.into_iter().map(anizm_option).collect(),
        fansubs: catalog.fansubs.into_iter().map(anizm_option).collect(),
    }
}

fn anizm_import_result(result: AnizmImportAnimeResult) -> JsAnizmImportAnimeResult {
    JsAnizmImportAnimeResult {
        created: result.created,
        existing_info_id: result.existing_info_id.map(|id| id as u32),
        existing_title: result.existing_title,
        response: result.response,
    }
}

fn anizm_mutation_response(response: AnizmMutationResponse) -> JsAnizmMutationResponse {
    JsAnizmMutationResponse {
        status: response.status as u32,
        body: response.body,
    }
}

fn endpoint_spec(spec: &capella::EndpointSpec) -> JsEndpointSpec {
    JsEndpointSpec {
        key: spec.key.to_owned(),
        method: spec.method.as_str().to_owned(),
        path: spec.path.to_owned(),
        auth: enum_name(spec.auth),
        request: enum_name(spec.request),
        response: enum_name(spec.response),
        description: spec.description.to_owned(),
    }
}

fn endpoint_options(value: Option<&str>) -> Result<capella::EndpointOptions> {
    capella::EndpointOptions::from_json(value.unwrap_or("")).map_err(binding_error)
}

fn enum_name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn json_args(value: Option<&str>) -> Result<Vec<serde_json::Value>> {
    let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let value: serde_json::Value = serde_json::from_str(value)
        .map_err(|error| Error::from_reason(format!("invalid argsJson: {error}")))?;
    Ok(match value {
        serde_json::Value::Array(values) => values,
        value => vec![value],
    })
}

fn json_scalar(value: &str) -> serde_json::Value {
    serde_json::from_str(value).unwrap_or_else(|_| serde_json::Value::String(value.to_owned()))
}

fn binding_error(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}
