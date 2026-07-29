use std::{
    any::Any,
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

use capella::{
    animecix::{
        AnimeciXClient, MediaType as AnimeciXMediaType, VideoPayload as AnimeciXVideoPayload,
        VideoTitle as AnimeciXVideoTitle,
    },
    anizm::{
        AnizmClient, EpisodeCreate as AnizmEpisodeCreate,
        TranslationCreate as AnizmTranslationCreate, VideoCreate as AnizmVideoCreate,
    },
    openanime::{EpisodeSource, Fansub, FansubUpdate, OpenAnimeClient, Player, PlayerProvider},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Opaque OpenAnime client and private Tokio runtime.
pub struct CapellaClient {
    inner: OpenAnimeClient,
    runtime: tokio::runtime::Runtime,
}

/// Opaque AnimeciX client and private Tokio runtime.
pub struct CapellaAnimeciXClient {
    inner: AnimeciXClient,
    runtime: tokio::runtime::Runtime,
}

/// Result returned when constructing an opaque AnimeciX client.
#[repr(C)]
pub struct CapellaAnimeciXClientResult {
    /// Non-null on success. Release with `capella_animecix_client_free`.
    pub client: *mut CapellaAnimeciXClient,
    /// Non-null on failure. Release with `capella_string_free`.
    pub error: *mut c_char,
}

/// Opaque Anizm client and private Tokio runtime.
pub struct CapellaAnizmClient {
    inner: AnizmClient,
    runtime: tokio::runtime::Runtime,
}

/// Result returned when constructing an opaque Anizm client.
#[repr(C)]
pub struct CapellaAnizmClientResult {
    /// Non-null on success. Release with `capella_anizm_client_free`.
    pub client: *mut CapellaAnizmClient,
    /// Non-null on failure. Release with `capella_string_free`.
    pub error: *mut c_char,
}

/// Result returned when constructing an opaque client.
#[repr(C)]
pub struct CapellaClientResult {
    /// Non-null on success. Release with `capella_client_free`.
    pub client: *mut CapellaClient,
    /// Non-null on failure. Release with `capella_string_free`.
    pub error: *mut c_char,
}

/// UTF-8 result returned by Capella C operations.
#[repr(C)]
pub struct CapellaResult {
    /// Non-null on success. JSON unless the function documents otherwise.
    /// Release with `capella_string_free`.
    pub data: *mut c_char,
    /// Non-null on failure. Release with `capella_string_free`.
    pub error: *mut c_char,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishRequest {
    slug: Option<String>,
    mal_id: Option<u64>,
    title: Option<String>,
    season: u32,
    episode: u32,
    source: PublishSource,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishSource {
    fansub_secure_name: String,
    contributors: Option<String>,
    player_number: u8,
    url: String,
    extra: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FansubUpdateRequest {
    name: Option<String>,
    about: Option<String>,
    website: Option<String>,
    discord: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnimeciXVideoTitleRequest {
    name: String,
    poster: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnimeciXVideoPayloadRequest {
    name: Option<String>,
    extra: String,
    thumbnail: Option<String>,
    url: String,
    template: i64,
    title_id: i64,
    season_num: Option<i64>,
    episode_num: Option<i64>,
    quality: Option<String>,
    language: Option<String>,
    category: Option<String>,
    order: Option<i64>,
    machine_translate: Option<bool>,
    hardcode: Option<bool>,
    title: Option<AnimeciXVideoTitleRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnimeciXMultipleRequest {
    payload: AnimeciXVideoPayloadRequest,
    links: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnizmEpisodeCreateRequest {
    anime_id: u64,
    number: String,
    episode_type: String,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    title_suffix: String,
    translator: String,
    encoder: String,
    fansub_id: u64,
    #[serde(default)]
    bluray: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnizmTranslationCreateRequest {
    anime_id: u64,
    episode_id: u64,
    translator: String,
    fansub_id: u64,
    encoder: String,
    #[serde(default)]
    bluray: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnizmVideoCreateRequest {
    anime_id: u64,
    episode_id: u64,
    translation_id: u64,
    embed: String,
    uploader_identifier: Option<String>,
}

/// Return the Capella ABI version. The returned static string must not be
/// freed.
#[unsafe(no_mangle)]
pub extern "C" fn capella_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Generate an OpenAnime Vanguard header value from a session ID.
///
/// # Safety
///
/// `session_id` must point to a valid, NUL-terminated UTF-8 string for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_gateway_token(session_id: *const c_char) -> CapellaResult {
    ffi_result(|| {
        let session_id = unsafe { required_string(session_id, "session_id") }?;
        capella::vanp::gateway_token(session_id).map_err(|error| error.to_string())
    })
}

/// Create an anonymous client when both pointers are null, or an authenticated
/// client when both point to UTF-8 strings.
///
/// # Safety
///
/// Every non-null argument must point to a valid, NUL-terminated UTF-8 string
/// for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_new(
    email: *const c_char,
    password: *const c_char,
) -> CapellaClientResult {
    ffi_client_result(|| {
        let email = unsafe { optional_string(email, "email") }?;
        let password = unsafe { optional_string(password, "password") }?;
        let inner = match (email, password) {
            (None, None) => OpenAnimeClient::new(),
            (Some(email), Some(password)) => OpenAnimeClient::with_credentials(email, password),
            _ => {
                return Err(
                    "email and password must either both be supplied or both be null".to_owned(),
                );
            }
        }
        .map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not create Tokio runtime: {error}"))?;
        Ok(CapellaClient { inner, runtime })
    })
}

/// Release a client returned by `capella_client_new`. Passing null is allowed.
///
/// # Safety
///
/// A non-null pointer must have been returned by `capella_client_new`, must not
/// already have been freed, and must not be in use by another call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_free(client: *mut CapellaClient) {
    if !client.is_null() {
        unsafe { drop(Box::from_raw(client)) };
    }
}

/// Authenticate immediately. Returns the JSON literal `null` on success.
///
/// # Safety
///
/// `client` must be a live pointer returned by `capella_client_new` and remain
/// valid for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_authenticate(client: *mut CapellaClient) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        client
            .runtime
            .block_on(client.inner.authenticate())
            .map_err(|error| error.to_string())?;
        Ok("null".to_owned())
    })
}

/// Search OpenAnime. Returns a JSON array.
///
/// # Safety
///
/// `client` must be a live client pointer. `query` must point to a valid,
/// NUL-terminated UTF-8 string. Both must remain valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_search(
    client: *mut CapellaClient,
    query: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let query = unsafe { required_string(query, "query") }?;
        let hits = client
            .runtime
            .block_on(client.inner.search(query))
            .map_err(|error| error.to_string())?;
        let hits = hits
            .into_iter()
            .map(|hit| {
                json!({
                    "id": hit.id,
                    "slug": hit.slug,
                    "english": hit.english,
                    "turkish": hit.turkish,
                    "romaji": hit.romaji,
                })
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&hits).map_err(|error| error.to_string())
    })
}

/// List public fansubs as JSON.
///
/// # Safety
///
/// `client` must be a live client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_public_fansubs(
    client: *mut CapellaClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansubs = client
            .runtime
            .block_on(client.inner.public_fansubs())
            .map_err(|error| error.to_string())?;
        fansubs_json(fansubs)
    })
}

/// List fansubs available to the authenticated account as JSON.
///
/// # Safety
///
/// `client` must be a live client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_available_fansubs(
    client: *mut CapellaClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansubs = client
            .runtime
            .block_on(client.inner.available_fansubs())
            .map_err(|error| error.to_string())?;
        fansubs_json(fansubs)
    })
}

/// Return the authenticated user object as JSON.
///
/// # Safety
///
/// `client` must be a live client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_current_user(client: *mut CapellaClient) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        client
            .runtime
            .block_on(client.inner.current_user())
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Return one fansub by ID or secure name as JSON.
///
/// # Safety
///
/// `client` must be live and `id_or_secure_name` must be valid, NUL-terminated
/// UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_fansub(
    client: *mut CapellaClient,
    id_or_secure_name: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let id = unsafe { required_string(id_or_secure_name, "id_or_secure_name") }?;
        client
            .runtime
            .block_on(client.inner.fansub(id))
            .map(|fansub| fansub.raw.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Create a fansub and return the API response as JSON, or JSON `null` for an
/// empty success response.
///
/// # Safety
///
/// `client` must be live and `name` must be valid, NUL-terminated UTF-8 for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_create_fansub(
    client: *mut CapellaClient,
    name: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let name = unsafe { required_string(name, "name") }?;
        client
            .runtime
            .block_on(client.inner.create_fansub(name))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Update fansub profile fields. `update_json` accepts optional `name`,
/// `about`, `website`, and `discord` string fields.
///
/// # Safety
///
/// `client` must be live and both string pointers must be valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_update_fansub(
    client: *mut CapellaClient,
    id_or_secure_name: *const c_char,
    update_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let id = unsafe { required_string(id_or_secure_name, "id_or_secure_name") }?;
        let update_json = unsafe { required_string(update_json, "update_json") }?;
        let update: FansubUpdateRequest = serde_json::from_str(update_json)
            .map_err(|error| format!("invalid fansub update JSON: {error}"))?;
        client
            .runtime
            .block_on(client.inner.update_fansub(
                id,
                &FansubUpdate {
                    name: update.name,
                    about: update.about,
                    website: update.website,
                    discord: update.discord,
                },
            ))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Return a fansub's member list as JSON.
///
/// # Safety
///
/// `client` must be live and `fansub_id` must be valid, NUL-terminated UTF-8
/// for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_fansub_members(
    client: *mut CapellaClient,
    fansub_id: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansub_id = unsafe { required_string(fansub_id, "fansub_id") }?;
        client
            .runtime
            .block_on(client.inner.fansub_members(fansub_id))
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Add a user to a fansub.
///
/// # Safety
///
/// `client` must be live and both string pointers must be valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_add_fansub_member(
    client: *mut CapellaClient,
    fansub_id: *const c_char,
    username_or_user_id: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansub_id = unsafe { required_string(fansub_id, "fansub_id") }?;
        let user = unsafe { required_string(username_or_user_id, "username_or_user_id") }?;
        client
            .runtime
            .block_on(client.inner.add_fansub_member(fansub_id, user))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Change a fansub member's role.
///
/// # Safety
///
/// `client` must be live and all string pointers must be valid, NUL-terminated
/// UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_update_fansub_member_role(
    client: *mut CapellaClient,
    fansub_id: *const c_char,
    user_id: *const c_char,
    role: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansub_id = unsafe { required_string(fansub_id, "fansub_id") }?;
        let user_id = unsafe { required_string(user_id, "user_id") }?;
        let role = unsafe { required_string(role, "role") }?;
        client
            .runtime
            .block_on(
                client
                    .inner
                    .update_fansub_member_role(fansub_id, user_id, role),
            )
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Remove a user from a fansub.
///
/// # Safety
///
/// `client` must be live and both string pointers must be valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_remove_fansub_member(
    client: *mut CapellaClient,
    fansub_id: *const c_char,
    user_id: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let fansub_id = unsafe { required_string(fansub_id, "fansub_id") }?;
        let user_id = unsafe { required_string(user_id, "user_id") }?;
        client
            .runtime
            .block_on(client.inner.remove_fansub_member(fansub_id, user_id))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Return season detail as JSON.
///
/// # Safety
///
/// `client` must be live and `slug` must be valid, NUL-terminated UTF-8 for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_season(
    client: *mut CapellaClient,
    slug: *const c_char,
    season: u32,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let slug = unsafe { required_string(slug, "slug") }?;
        client
            .runtime
            .block_on(client.inner.season(slug, season))
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Return episode detail and fansub sources as JSON. `fansub_id` may be null.
///
/// # Safety
///
/// `client` must be live, `slug` must be valid NUL-terminated UTF-8, and a
/// non-null `fansub_id` must also be valid for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_episode(
    client: *mut CapellaClient,
    slug: *const c_char,
    season: u32,
    episode: u32,
    fansub_id: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let slug = unsafe { required_string(slug, "slug") }?;
        let fansub_id = unsafe { optional_string(fansub_id, "fansub_id") }?;
        client
            .runtime
            .block_on(client.inner.episode(slug, season, episode, fansub_id))
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Resolve an exact anime by MAL ID and return its raw OpenAnime detail JSON.
/// Pass a null title to let Capella obtain aliases from Jikan.
///
/// # Safety
///
/// `client` must be a live client pointer. A non-null `title` must point to a
/// valid, NUL-terminated UTF-8 string. Both must remain valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_resolve_mal_id(
    client: *mut CapellaClient,
    mal_id: u64,
    title: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let title = unsafe { optional_string(title, "title") }?;
        let anime = if let Some(title) = title {
            client
                .runtime
                .block_on(client.inner.resolve_mal_id_with_title(mal_id, title))
        } else {
            client.runtime.block_on(client.inner.resolve_mal_id(mal_id))
        }
        .map_err(|error| error.to_string())?;
        serde_json::to_string(&anime.raw).map_err(|error| error.to_string())
    })
}

/// Publish an episode source. `request_json` must have this shape:
///
/// `{ "slug"?: string, "malId"?: number, "title"?: string,
///    "season": number, "episode": number,
///    "source": { "fansubSecureName": string, "contributors"?: string,
///                "playerNumber": 1..13, "url": string, "extra"?: object } }`
///
/// Supply either `slug` or `malId`. The result is JSON containing `anime` when
/// MAL resolution was used and the OpenAnime mutation `response`.
///
/// # Safety
///
/// `client` must be a live client pointer. `request_json` must point to a
/// valid, NUL-terminated UTF-8 string. Both must remain valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_publish_episode(
    client: *mut CapellaClient,
    request_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let request_json = unsafe { required_string(request_json, "request_json") }?;
        let request: PublishRequest = serde_json::from_str(request_json)
            .map_err(|error| format!("invalid publish request JSON: {error}"))?;
        let source = publish_source(request.source)?;
        if let Some(slug) = request.slug {
            let response = client
                .runtime
                .block_on(client.inner.publish_episode(
                    &slug,
                    request.season,
                    request.episode,
                    &source,
                ))
                .map_err(|error| error.to_string())?;
            return serde_json::to_string(&json!({ "response": response }))
                .map_err(|error| error.to_string());
        }
        let mal_id = request
            .mal_id
            .ok_or_else(|| "publish request requires either `slug` or `malId`".to_owned())?;
        let published = if let Some(title) = request.title {
            client
                .runtime
                .block_on(client.inner.publish_episode_by_mal_id_with_title(
                    mal_id,
                    &title,
                    request.season,
                    request.episode,
                    &source,
                ))
        } else {
            client
                .runtime
                .block_on(client.inner.publish_episode_by_mal_id(
                    mal_id,
                    request.season,
                    request.episode,
                    &source,
                ))
        }
        .map_err(|error| error.to_string())?;
        serde_json::to_string(&json!({
            "anime": published.anime.raw,
            "response": published.response,
        }))
        .map_err(|error| error.to_string())
    })
}

/// Delete a full fansub source, or one resolution when `resolution` is
/// non-zero. Returns API response JSON or JSON `null`.
///
/// # Safety
///
/// `client` must be live and both string pointers must be valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_delete_episode_source(
    client: *mut CapellaClient,
    slug: *const c_char,
    season: u32,
    episode: u32,
    fansub_secure_name: *const c_char,
    resolution: u16,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let slug = unsafe { required_string(slug, "slug") }?;
        let fansub = unsafe { required_string(fansub_secure_name, "fansub_secure_name") }?;
        client
            .runtime
            .block_on(client.inner.delete_episode_source(
                slug,
                season,
                episode,
                fansub,
                (resolution != 0).then_some(resolution),
            ))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Upload or replace ASS subtitle content. `contributors` may be null. Returns
/// API response JSON or JSON `null`.
///
/// # Safety
///
/// `client` must be live; `slug`, `fansub_secure_name`, and `content` must be
/// valid NUL-terminated UTF-8. A non-null `contributors` must also be valid for
/// the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_upload_ass_subtitle(
    client: *mut CapellaClient,
    slug: *const c_char,
    season: u32,
    episode: u32,
    fansub_secure_name: *const c_char,
    content: *const c_char,
    contributors: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let slug = unsafe { required_string(slug, "slug") }?;
        let fansub = unsafe { required_string(fansub_secure_name, "fansub_secure_name") }?;
        let content = unsafe { required_string(content, "content") }?;
        let contributors = unsafe { optional_string(contributors, "contributors") }?;
        client
            .runtime
            .block_on(client.inner.upload_ass_subtitle(
                slug,
                season,
                episode,
                fansub,
                content,
                contributors,
            ))
            .map(optional_json)
            .map_err(|error| error.to_string())
    })
}

/// Return processed ASS subtitle data as JSON.
///
/// # Safety
///
/// `client` must be live and both string pointers must be valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_client_ass_subtitle(
    client: *mut CapellaClient,
    slug: *const c_char,
    season: u32,
    episode: u32,
    fansub_secure_name: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_client(client) }?;
        let slug = unsafe { required_string(slug, "slug") }?;
        let fansub = unsafe { required_string(fansub_secure_name, "fansub_secure_name") }?;
        client
            .runtime
            .block_on(client.inner.ass_subtitle(slug, season, episode, fansub))
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    })
}

/// Create an AnimeciX client from a required bearer token and optional login
/// credentials. Email and password must either both be null or both be valid
/// strings.
///
/// # Safety
///
/// Every non-null argument must point to valid, NUL-terminated UTF-8 for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_new(
    bearer_token: *const c_char,
    email: *const c_char,
    password: *const c_char,
) -> CapellaAnimeciXClientResult {
    ffi_animecix_client_result(|| {
        let token = unsafe { required_string(bearer_token, "bearer_token") }?;
        let email = unsafe { optional_string(email, "email") }?;
        let password = unsafe { optional_string(password, "password") }?;
        let inner = match (email, password) {
            (None, None) => AnimeciXClient::new(token),
            (Some(email), Some(password)) => {
                AnimeciXClient::with_credentials(token, email, password)
            }
            _ => {
                return Err(
                    "email and password must either both be supplied or both be null".to_owned(),
                );
            }
        }
        .map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not create Tokio runtime: {error}"))?;
        Ok(CapellaAnimeciXClient { inner, runtime })
    })
}

/// Release an AnimeciX client. Passing null is allowed.
///
/// # Safety
///
/// A non-null pointer must have been returned by `capella_animecix_client_new`,
/// must not already have been freed, and must not be in use by another call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_free(client: *mut CapellaAnimeciXClient) {
    if !client.is_null() {
        unsafe { drop(Box::from_raw(client)) };
    }
}

/// Authenticate an AnimeciX client. Returns JSON `null` on success.
///
/// # Safety
///
/// `client` must be a live AnimeciX client pointer for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_authenticate(
    client: *mut CapellaAnimeciXClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        client
            .runtime
            .block_on(client.inner.authenticate())
            .map_err(|error| error.to_string())?;
        Ok("null".to_owned())
    })
}

/// Search AnimeciX. Returns a JSON array of exact-resolution candidates.
///
/// # Safety
///
/// `client` must be live and `query` must point to valid, NUL-terminated UTF-8
/// for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_search(
    client: *mut CapellaAnimeciXClient,
    query: *const c_char,
    limit: u32,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let query = unsafe { required_string(query, "query") }?;
        let result = client
            .runtime
            .block_on(client.inner.search(query, limit))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Resolve a title by exact MAL ID. Returns a JSON object or JSON `null`.
///
/// # Safety
///
/// `client` must be live and `query` must point to valid, NUL-terminated UTF-8
/// for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_resolve_mal_id(
    client: *mut CapellaAnimeciXClient,
    query: *const c_char,
    mal_id: i64,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let query = unsafe { required_string(query, "query") }?;
        let result = client
            .runtime
            .block_on(client.inner.resolve_mal_id(query, mal_id))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Return AnimeciX translator templates as a JSON array.
///
/// # Safety
///
/// `client` must be a live AnimeciX client pointer for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_translators(
    client: *mut CapellaAnimeciXClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let result = client
            .runtime
            .block_on(client.inner.translators())
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Import a TMDB title. `media_type` must be `series` or `movies`.
///
/// # Safety
///
/// `client` must be live and both string pointers must contain valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_import_tmdb(
    client: *mut CapellaAnimeciXClient,
    tmdb_id: *const c_char,
    media_type: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let tmdb_id = unsafe { required_string(tmdb_id, "tmdb_id") }?;
        let media_type = unsafe { required_string(media_type, "media_type") }?;
        let media_type = AnimeciXMediaType::parse(media_type).map_err(|error| error.to_string())?;
        let result = client
            .runtime
            .block_on(client.inner.import_tmdb(tmdb_id, media_type))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Publish mixed multishare from a camelCase shared-video JSON object:
/// `{ "extra": string, "url": string, "template": number,
///    "titleId": number, "seasonNum"?: number, "episodeNum"?: number,
///    "name"?: string, "thumbnail"?: string, "quality"?: string,
///    "language"?: string, "category"?: string, "order"?: number,
///    "machineTranslate"?: bool, "hardcode"?: bool,
///    "title"?: { "name": string, "poster"?: string } }`.
///
/// # Safety
///
/// `client` must be live and `payload_json` must contain valid, NUL-terminated
/// UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_publish_multishare(
    client: *mut CapellaAnimeciXClient,
    payload_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let json = unsafe { required_string(payload_json, "payload_json") }?;
        let payload: AnimeciXVideoPayloadRequest = serde_json::from_str(json)
            .map_err(|error| format!("invalid AnimeciX video JSON: {error}"))?;
        let payload = animecix_video_payload(payload);
        let result = client
            .runtime
            .block_on(client.inner.publish_multishare(&payload))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Publish multiple links. `request_json` is
/// `{ "payload": <shared-video object>, "links": [string, ...] }`.
///
/// # Safety
///
/// `client` must be live and `request_json` must contain valid, NUL-terminated
/// UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_animecix_client_publish_multiple(
    client: *mut CapellaAnimeciXClient,
    request_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_animecix_client(client) }?;
        let json = unsafe { required_string(request_json, "request_json") }?;
        let request: AnimeciXMultipleRequest = serde_json::from_str(json)
            .map_err(|error| format!("invalid AnimeciX multiple JSON: {error}"))?;
        let payload = animecix_video_payload(request.payload);
        let result = client
            .runtime
            .block_on(client.inner.publish_multiple(&payload, &request.links))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Create an authenticated Anizm publishing client.
///
/// # Safety
///
/// Both arguments must point to valid, NUL-terminated UTF-8 strings for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_new(
    email: *const c_char,
    password: *const c_char,
) -> CapellaAnizmClientResult {
    ffi_anizm_client_result(|| {
        let email = unsafe { required_string(email, "email") }?;
        let password = unsafe { required_string(password, "password") }?;
        let inner =
            AnizmClient::with_credentials(email, password).map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not create Tokio runtime: {error}"))?;
        Ok(CapellaAnizmClient { inner, runtime })
    })
}

/// Release an Anizm client. Passing null is allowed.
///
/// # Safety
///
/// A non-null pointer must have been returned by `capella_anizm_client_new`,
/// must not already have been freed, and must not be in use by another call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_free(client: *mut CapellaAnizmClient) {
    if !client.is_null() {
        unsafe { drop(Box::from_raw(client)) };
    }
}

/// Authenticate an Anizm client. Returns the JSON literal `null` on success.
///
/// # Safety
///
/// `client` must be a live Anizm client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_authenticate(
    client: *mut CapellaAnizmClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        client
            .runtime
            .block_on(client.inner.authenticate())
            .map_err(|error| error.to_string())?;
        Ok("null".to_owned())
    })
}

/// Search Anizm and return a JSON search-page object. `page` is one-based.
///
/// # Safety
///
/// `client` must be live and `query` must point to valid, NUL-terminated UTF-8
/// for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_search(
    client: *mut CapellaAnizmClient,
    query: *const c_char,
    page: u32,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let query = unsafe { required_string(query, "query") }?;
        let result = client
            .runtime
            .block_on(client.inner.search_page(query, page))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Return the authenticated account's anime and fansub selectors as JSON.
///
/// # Safety
///
/// `client` must be a live Anizm client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_publishing_catalog(
    client: *mut CapellaAnizmClient,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let result = client
            .runtime
            .block_on(client.inner.publishing_catalog())
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Return existing episode selector options for an anime as JSON.
///
/// # Safety
///
/// `client` must be a live Anizm client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_episodes_for_anime(
    client: *mut CapellaAnizmClient,
    anime_id: u64,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let result = client
            .runtime
            .block_on(client.inner.episodes_for_anime(anime_id))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Return translation/fansub relation options for an episode as JSON.
///
/// # Safety
///
/// `client` must be a live Anizm client pointer for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_translation_relations(
    client: *mut CapellaAnizmClient,
    anime_id: u64,
    episode_id: u64,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let result = client
            .runtime
            .block_on(client.inner.translation_relations(anime_id, episode_id))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Import a MAL entry. The result distinguishes a new import from HTTP 409
/// for an existing anime.
///
/// # Safety
///
/// `client` must be live and `turkish_summary` must point to valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_import_anime(
    client: *mut CapellaAnizmClient,
    mal_id: u64,
    turkish_summary: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let summary = unsafe { required_string(turkish_summary, "turkish_summary") }?;
        let result = client
            .runtime
            .block_on(client.inner.import_anime(mal_id, summary))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Create an Anizm episode from a camelCase JSON request:
/// `{ "animeId": number, "number": string, "episodeType": string,
///    "hidden"?: bool, "titleSuffix"?: string, "translator": string,
///    "encoder": string, "fansubId": number, "bluray"?: bool }`.
///
/// # Safety
///
/// `client` must be live and `request_json` must point to valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_add_episode(
    client: *mut CapellaAnizmClient,
    request_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let json = unsafe { required_string(request_json, "request_json") }?;
        let request: AnizmEpisodeCreateRequest = serde_json::from_str(json)
            .map_err(|error| format!("invalid Anizm episode JSON: {error}"))?;
        let result = client
            .runtime
            .block_on(client.inner.add_episode(&AnizmEpisodeCreate {
                anime_id: request.anime_id,
                number: request.number,
                episode_type: request.episode_type,
                hidden: request.hidden,
                title_suffix: request.title_suffix,
                translator: request.translator,
                encoder: request.encoder,
                fansub_id: request.fansub_id,
                bluray: request.bluray,
            }))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Add an Anizm translation relation from a camelCase JSON request:
/// `{ "animeId": number, "episodeId": number, "translator": string,
///    "fansubId": number, "encoder": string, "bluray"?: bool }`.
///
/// # Safety
///
/// `client` must be live and `request_json` must point to valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_add_translation(
    client: *mut CapellaAnizmClient,
    request_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let json = unsafe { required_string(request_json, "request_json") }?;
        let request: AnizmTranslationCreateRequest = serde_json::from_str(json)
            .map_err(|error| format!("invalid Anizm translation JSON: {error}"))?;
        let result = client
            .runtime
            .block_on(client.inner.add_translation(&AnizmTranslationCreate {
                anime_id: request.anime_id,
                episode_id: request.episode_id,
                translator: request.translator,
                fansub_id: request.fansub_id,
                encoder: request.encoder,
                bluray: request.bluray,
            }))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Add an Anizm player/video from a camelCase JSON request:
/// `{ "animeId": number, "episodeId": number, "translationId": number,
///    "embed": string, "uploaderIdentifier"?: string }`.
///
/// # Safety
///
/// `client` must be live and `request_json` must point to valid,
/// NUL-terminated UTF-8 for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_anizm_client_add_video(
    client: *mut CapellaAnizmClient,
    request_json: *const c_char,
) -> CapellaResult {
    ffi_result(|| {
        let client = unsafe { required_anizm_client(client) }?;
        let json = unsafe { required_string(request_json, "request_json") }?;
        let request: AnizmVideoCreateRequest = serde_json::from_str(json)
            .map_err(|error| format!("invalid Anizm video JSON: {error}"))?;
        let result = client
            .runtime
            .block_on(client.inner.add_video(&AnizmVideoCreate {
                anime_id: request.anime_id,
                episode_id: request.episode_id,
                translation_id: request.translation_id,
                embed: request.embed,
                uploader_identifier: request.uploader_identifier,
            }))
            .map_err(|error| error.to_string())?;
        serde_json::to_string(&result).map_err(|error| error.to_string())
    })
}

/// Release a string returned in `CapellaResult` or either client-result type.
/// Passing null is allowed.
///
/// # Safety
///
/// A non-null pointer must be an owned string returned by Capella and must not
/// already have been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn capella_string_free(value: *mut c_char) {
    if !value.is_null() {
        unsafe { drop(CString::from_raw(value)) };
    }
}

fn animecix_video_payload(payload: AnimeciXVideoPayloadRequest) -> AnimeciXVideoPayload {
    AnimeciXVideoPayload {
        name: payload.name,
        extra: payload.extra,
        thumbnail: payload.thumbnail,
        url: payload.url,
        template: payload.template,
        title_id: payload.title_id,
        season_num: payload.season_num,
        episode_num: payload.episode_num,
        quality: payload.quality.unwrap_or_else(|| "regular".to_owned()),
        language: payload.language.unwrap_or_else(|| "tr".to_owned()),
        category: payload.category.unwrap_or_else(|| "full".to_owned()),
        order: payload.order.unwrap_or(0),
        machine_translate: payload.machine_translate.unwrap_or(false),
        hardcode: payload.hardcode.unwrap_or(false),
        title: payload.title.map(|title| AnimeciXVideoTitle {
            name: title.name,
            poster: title.poster,
        }),
    }
}

fn fansubs_json(fansubs: Vec<Fansub>) -> Result<String, String> {
    let values = fansubs
        .into_iter()
        .map(|fansub| fansub.raw)
        .collect::<Vec<_>>();
    serde_json::to_string(&values).map_err(|error| error.to_string())
}

fn optional_json(value: Option<Value>) -> String {
    value.unwrap_or(Value::Null).to_string()
}

fn publish_source(source: PublishSource) -> Result<EpisodeSource, String> {
    let mut player = Player::new(PlayerProvider::Adapter(source.player_number), source.url)
        .map_err(|error| error.to_string())?;
    if let Some(extra) = source.extra {
        player = player.with_extra(extra);
    }
    let mut episode =
        EpisodeSource::new(source.fansub_secure_name, player).map_err(|error| error.to_string())?;
    if let Some(contributors) = source.contributors {
        episode = episode.contributors(contributors);
    }
    Ok(episode)
}

fn ffi_result(action: impl FnOnce() -> Result<String, String>) -> CapellaResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(data)) => CapellaResult {
            data: owned_string(data),
            error: ptr::null_mut(),
        },
        Ok(Err(error)) => CapellaResult {
            data: ptr::null_mut(),
            error: owned_string(error),
        },
        Err(payload) => CapellaResult {
            data: ptr::null_mut(),
            error: owned_string(format!("Capella panicked: {}", panic_message(payload))),
        },
    }
}

fn ffi_client_result(
    action: impl FnOnce() -> Result<CapellaClient, String>,
) -> CapellaClientResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(client)) => CapellaClientResult {
            client: Box::into_raw(Box::new(client)),
            error: ptr::null_mut(),
        },
        Ok(Err(error)) => CapellaClientResult {
            client: ptr::null_mut(),
            error: owned_string(error),
        },
        Err(payload) => CapellaClientResult {
            client: ptr::null_mut(),
            error: owned_string(format!("Capella panicked: {}", panic_message(payload))),
        },
    }
}

fn ffi_animecix_client_result(
    action: impl FnOnce() -> Result<CapellaAnimeciXClient, String>,
) -> CapellaAnimeciXClientResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(client)) => CapellaAnimeciXClientResult {
            client: Box::into_raw(Box::new(client)),
            error: ptr::null_mut(),
        },
        Ok(Err(error)) => CapellaAnimeciXClientResult {
            client: ptr::null_mut(),
            error: owned_string(error),
        },
        Err(payload) => CapellaAnimeciXClientResult {
            client: ptr::null_mut(),
            error: owned_string(format!("Capella panicked: {}", panic_message(payload))),
        },
    }
}

fn ffi_anizm_client_result(
    action: impl FnOnce() -> Result<CapellaAnizmClient, String>,
) -> CapellaAnizmClientResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(client)) => CapellaAnizmClientResult {
            client: Box::into_raw(Box::new(client)),
            error: ptr::null_mut(),
        },
        Ok(Err(error)) => CapellaAnizmClientResult {
            client: ptr::null_mut(),
            error: owned_string(error),
        },
        Err(payload) => CapellaAnizmClientResult {
            client: ptr::null_mut(),
            error: owned_string(format!("Capella panicked: {}", panic_message(payload))),
        },
    }
}

unsafe fn required_client<'a>(client: *mut CapellaClient) -> Result<&'a CapellaClient, String> {
    unsafe { client.as_ref() }.ok_or_else(|| "client cannot be null".to_owned())
}

unsafe fn required_animecix_client<'a>(
    client: *mut CapellaAnimeciXClient,
) -> Result<&'a CapellaAnimeciXClient, String> {
    unsafe { client.as_ref() }.ok_or_else(|| "AnimeciX client cannot be null".to_owned())
}

unsafe fn required_anizm_client<'a>(
    client: *mut CapellaAnizmClient,
) -> Result<&'a CapellaAnizmClient, String> {
    unsafe { client.as_ref() }.ok_or_else(|| "Anizm client cannot be null".to_owned())
}

unsafe fn required_string<'a>(value: *const c_char, name: &str) -> Result<&'a str, String> {
    if value.is_null() {
        return Err(format!("{name} cannot be null"));
    }
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|error| format!("{name} is not valid UTF-8: {error}"))
}

unsafe fn optional_string<'a>(value: *const c_char, name: &str) -> Result<Option<&'a str>, String> {
    if value.is_null() {
        Ok(None)
    } else {
        unsafe { required_string(value, name) }.map(Some)
    }
}

fn owned_string(value: impl Into<String>) -> *mut c_char {
    let value = value.into().replace('\0', "\\u0000");
    CString::new(value)
        .expect("NUL bytes were escaped")
        .into_raw()
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_owned()
    }
}
