#ifndef CAPELLA_H
#define CAPELLA_H

#pragma once

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * Opaque AnimeciX client and private Tokio runtime.
 */
typedef struct CapellaAnimeciXClient CapellaAnimeciXClient;

/**
 * Opaque Anizm client and private Tokio runtime.
 */
typedef struct CapellaAnizmClient CapellaAnizmClient;

/**
 * Opaque OpenAnime client and private Tokio runtime.
 */
typedef struct CapellaClient CapellaClient;

/**
 * Opaque real-time connection and the Tokio runtime hosting its background
 * WebSocket/Socket.IO/SSE task.
 */
typedef struct CapellaRealtime CapellaRealtime;

/**
 * UTF-8 result returned by Capella C operations.
 */
typedef struct CapellaResult {
  /**
   * Non-null on success. JSON unless the function documents otherwise.
   * Release with `capella_string_free`.
   */
  char *data;
  /**
   * Non-null on failure. Release with `capella_string_free`.
   */
  char *error;
} CapellaResult;

/**
 * Result returned when constructing an opaque client.
 */
typedef struct CapellaClientResult {
  /**
   * Non-null on success. Release with `capella_client_free`.
   */
  struct CapellaClient *client;
  /**
   * Non-null on failure. Release with `capella_string_free`.
   */
  char *error;
} CapellaClientResult;

/**
 * Result returned when constructing an opaque real-time connection.
 */
typedef struct CapellaRealtimeResult {
  /**
   * Non-null on success. Release with `capella_realtime_free`.
   */
  struct CapellaRealtime *connection;
  /**
   * Non-null on failure. Release with `capella_string_free`.
   */
  char *error;
} CapellaRealtimeResult;

/**
 * Result returned when constructing an opaque AnimeciX client.
 */
typedef struct CapellaAnimeciXClientResult {
  /**
   * Non-null on success. Release with `capella_animecix_client_free`.
   */
  struct CapellaAnimeciXClient *client;
  /**
   * Non-null on failure. Release with `capella_string_free`.
   */
  char *error;
} CapellaAnimeciXClientResult;

/**
 * Result returned when constructing an opaque Anizm client.
 */
typedef struct CapellaAnizmClientResult {
  /**
   * Non-null on success. Release with `capella_anizm_client_free`.
   */
  struct CapellaAnizmClient *client;
  /**
   * Non-null on failure. Release with `capella_string_free`.
   */
  char *error;
} CapellaAnizmClientResult;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * Return the Capella ABI version. The returned static string must not be
 * freed.
 */
const char *capella_version(void);

/**
 * Generate an OpenAnime Vanguard header value from a session ID.
 *
 * # Safety
 *
 * `session_id` must point to a valid, NUL-terminated UTF-8 string for the
 * duration of this call.
 */
struct CapellaResult capella_gateway_token(const char *session_id);

/**
 * Create an anonymous client when both pointers are null, or an authenticated
 * client when both point to UTF-8 strings.
 *
 * # Safety
 *
 * Every non-null argument must point to a valid, NUL-terminated UTF-8 string
 * for the duration of this call.
 */
struct CapellaClientResult capella_client_new(const char *email, const char *password);

/**
 * Release a client returned by `capella_client_new`. Passing null is allowed.
 *
 * # Safety
 *
 * A non-null pointer must have been returned by `capella_client_new`, must not
 * already have been freed, and must not be in use by another call.
 */
void capella_client_free(struct CapellaClient *client);

/**
 * Authenticate immediately. Returns the JSON literal `null` on success.
 *
 * # Safety
 *
 * `client` must be a live pointer returned by `capella_client_new` and remain
 * valid for the duration of this call.
 */
struct CapellaResult capella_client_authenticate(struct CapellaClient *client);

/**
 * Return the complete OpenAnime HTTP endpoint catalog as JSON.
 *
 * # Safety
 *
 * `client` must be a live client pointer for the duration of this call.
 */
struct CapellaResult capella_client_endpoints(struct CapellaClient *client);

/**
 * Execute any OpenAnime catalog endpoint. `options_json` is the camelCase
 * JSON form of `EndpointOptions` and may be null for defaults.
 *
 * # Safety
 *
 * `client` and `endpoint` must be valid; a non-null `options_json` must be a
 * valid NUL-terminated UTF-8 string for this call.
 */
struct CapellaResult capella_client_request(struct CapellaClient *client,
                                            const char *endpoint,
                                            const char *options_json);

/**
 * Search OpenAnime. Returns a JSON array.
 *
 * # Safety
 *
 * `client` must be a live client pointer. `query` must point to a valid,
 * NUL-terminated UTF-8 string. Both must remain valid for this call.
 */
struct CapellaResult capella_client_search(struct CapellaClient *client, const char *query);

/**
 * List public fansubs as JSON.
 *
 * # Safety
 *
 * `client` must be a live client pointer for the duration of this call.
 */
struct CapellaResult capella_client_public_fansubs(struct CapellaClient *client);

/**
 * List fansubs available to the authenticated account as JSON.
 *
 * # Safety
 *
 * `client` must be a live client pointer for the duration of this call.
 */
struct CapellaResult capella_client_available_fansubs(struct CapellaClient *client);

/**
 * Return the authenticated user object as JSON.
 *
 * # Safety
 *
 * `client` must be a live client pointer for the duration of this call.
 */
struct CapellaResult capella_client_current_user(struct CapellaClient *client);

/**
 * Return one fansub by ID or secure name as JSON.
 *
 * # Safety
 *
 * `client` must be live and `id_or_secure_name` must be valid, NUL-terminated
 * UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_fansub(struct CapellaClient *client,
                                           const char *id_or_secure_name);

/**
 * Create a fansub and return the API response as JSON, or JSON `null` for an
 * empty success response.
 *
 * # Safety
 *
 * `client` must be live and `name` must be valid, NUL-terminated UTF-8 for the
 * duration of this call.
 */
struct CapellaResult capella_client_create_fansub(struct CapellaClient *client, const char *name);

/**
 * Update fansub profile fields. `update_json` accepts optional `name`,
 * `about`, `website`, and `discord` string fields.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must be valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_update_fansub(struct CapellaClient *client,
                                                  const char *id_or_secure_name,
                                                  const char *update_json);

/**
 * Return a fansub's member list as JSON.
 *
 * # Safety
 *
 * `client` must be live and `fansub_id` must be valid, NUL-terminated UTF-8
 * for the duration of this call.
 */
struct CapellaResult capella_client_fansub_members(struct CapellaClient *client,
                                                   const char *fansub_id);

/**
 * Add a user to a fansub.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must be valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_add_fansub_member(struct CapellaClient *client,
                                                      const char *fansub_id,
                                                      const char *username_or_user_id);

/**
 * Change a fansub member's role.
 *
 * # Safety
 *
 * `client` must be live and all string pointers must be valid, NUL-terminated
 * UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_update_fansub_member_role(struct CapellaClient *client,
                                                              const char *fansub_id,
                                                              const char *user_id,
                                                              const char *role);

/**
 * Remove a user from a fansub.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must be valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_remove_fansub_member(struct CapellaClient *client,
                                                         const char *fansub_id,
                                                         const char *user_id);

/**
 * Return season detail as JSON.
 *
 * # Safety
 *
 * `client` must be live and `slug` must be valid, NUL-terminated UTF-8 for the
 * duration of this call.
 */
struct CapellaResult capella_client_season(struct CapellaClient *client,
                                           const char *slug,
                                           uint32_t season);

/**
 * Return episode detail and fansub sources as JSON. `fansub_id` may be null.
 *
 * # Safety
 *
 * `client` must be live, `slug` must be valid NUL-terminated UTF-8, and a
 * non-null `fansub_id` must also be valid for the duration of this call.
 */
struct CapellaResult capella_client_episode(struct CapellaClient *client,
                                            const char *slug,
                                            uint32_t season,
                                            uint32_t episode,
                                            const char *fansub_id);

/**
 * Resolve an exact anime by MAL ID and return its raw OpenAnime detail JSON.
 * Pass a null title to let Capella obtain aliases from Jikan.
 *
 * # Safety
 *
 * `client` must be a live client pointer. A non-null `title` must point to a
 * valid, NUL-terminated UTF-8 string. Both must remain valid for this call.
 */
struct CapellaResult capella_client_resolve_mal_id(struct CapellaClient *client,
                                                   uint64_t mal_id,
                                                   const char *title);

/**
 * Publish an episode source. `request_json` must have this shape:
 *
 * `{ "slug"?: string, "malId"?: number, "title"?: string,
 *    "season": number, "episode": number,
 *    "source": { "fansubSecureName": string, "contributors"?: string,
 *                "playerNumber": 1..11, "url": string, "extra"?: object } }`
 *
 * Supply either `slug` or `malId`. The result is JSON containing `anime` when
 * MAL resolution was used and the OpenAnime mutation `response`.
 *
 * # Safety
 *
 * `client` must be a live client pointer. `request_json` must point to a
 * valid, NUL-terminated UTF-8 string. Both must remain valid for this call.
 */
struct CapellaResult capella_client_publish_episode(struct CapellaClient *client,
                                                    const char *request_json);

/**
 * Delete a full fansub source, or one resolution when `resolution` is
 * non-zero. Returns API response JSON or JSON `null`.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must be valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_delete_episode_source(struct CapellaClient *client,
                                                          const char *slug,
                                                          uint32_t season,
                                                          uint32_t episode,
                                                          const char *fansub_secure_name,
                                                          uint16_t resolution);

/**
 * Upload or replace ASS subtitle content. `contributors` may be null. Returns
 * API response JSON or JSON `null`.
 *
 * # Safety
 *
 * `client` must be live; `slug`, `fansub_secure_name`, and `content` must be
 * valid NUL-terminated UTF-8. A non-null `contributors` must also be valid for
 * the duration of this call.
 */
struct CapellaResult capella_client_upload_ass_subtitle(struct CapellaClient *client,
                                                        const char *slug,
                                                        uint32_t season,
                                                        uint32_t episode,
                                                        const char *fansub_secure_name,
                                                        const char *content,
                                                        const char *contributors);

/**
 * Return processed ASS subtitle data as JSON.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must be valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_client_ass_subtitle(struct CapellaClient *client,
                                                 const char *slug,
                                                 uint32_t season,
                                                 uint32_t episode,
                                                 const char *fansub_secure_name);

/**
 * Open any streaming OpenAnime catalog endpoint as a real-time event handle.
 *
 * # Safety
 *
 * `client` and `endpoint` must be valid. `options_json` may be null.
 */
struct CapellaRealtimeResult capella_client_stream_endpoint(struct CapellaClient *client,
                                                            const char *endpoint,
                                                            const char *options_json);

/**
 * Connect OpenAnime's authenticated latest-episode WebSocket.
 *
 * # Safety
 *
 * `client` must be a live OpenAnime client pointer for this call.
 */
struct CapellaRealtimeResult capella_client_latest_episode_gateway(struct CapellaClient *client);

/**
 * Connect the OpenAnime Watch Together Socket.IO service.
 *
 * # Safety
 *
 * `client` must be a live OpenAnime client pointer for this call.
 */
struct CapellaRealtimeResult capella_client_watch_together(struct CapellaClient *client);

/**
 * Create and authenticate an OpenAnime Watch Together room.
 *
 * # Safety
 *
 * `client` and `anime_json` must be valid for this call.
 */
struct CapellaRealtimeResult capella_client_create_watch_together(struct CapellaClient *client,
                                                                  const char *anime_json,
                                                                  double timestamp);

/**
 * Join and authenticate an OpenAnime Watch Together room. `password` may be
 * null.
 *
 * # Safety
 *
 * `client`, `room_code`, and `anime_json` must be valid. A non-null password
 * must also be valid NUL-terminated UTF-8 for this call.
 */
struct CapellaRealtimeResult capella_client_join_watch_together(struct CapellaClient *client,
                                                                const char *room_code,
                                                                const char *password,
                                                                const char *anime_json,
                                                                double timestamp);

/**
 * Open OpenAnime's authenticated notification SSE stream.
 *
 * # Safety
 *
 * `client` must be a live OpenAnime client pointer for this call.
 */
struct CapellaRealtimeResult capella_client_notification_stream(struct CapellaClient *client);

/**
 * Open OpenAnime's streamed AI search. `challenge_token` may be null.
 *
 * # Safety
 *
 * `client`, `query`, and `mode` must be valid. A non-null challenge token
 * must also be valid NUL-terminated UTF-8 for this call.
 */
struct CapellaRealtimeResult capella_client_ai_search_stream(struct CapellaClient *client,
                                                             const char *query,
                                                             const char *mode,
                                                             const char *challenge_token);

/**
 * Create an AnimeciX client from an optional bearer token and optional login
 * credentials. A null/empty token enables public or session-only use. Email
 * and password must either both be null or both be valid strings.
 *
 * # Safety
 *
 * Every non-null argument must point to valid, NUL-terminated UTF-8 for the
 * duration of this call.
 */
struct CapellaAnimeciXClientResult capella_animecix_client_new(const char *bearer_token,
                                                               const char *email,
                                                               const char *password);

/**
 * Release an AnimeciX client. Passing null is allowed.
 *
 * # Safety
 *
 * A non-null pointer must have been returned by `capella_animecix_client_new`,
 * must not already have been freed, and must not be in use by another call.
 */
void capella_animecix_client_free(struct CapellaAnimeciXClient *client);

/**
 * Authenticate an AnimeciX client. Returns JSON `null` on success.
 *
 * # Safety
 *
 * `client` must be a live AnimeciX client pointer for this call.
 */
struct CapellaResult capella_animecix_client_authenticate(struct CapellaAnimeciXClient *client);

/**
 * Return the complete AnimeciX HTTP endpoint catalog as JSON.
 *
 * # Safety
 *
 * `client` must be live for this call.
 */
struct CapellaResult capella_animecix_client_endpoints(struct CapellaAnimeciXClient *client);

/**
 * Execute any AnimeciX catalog endpoint.
 *
 * # Safety
 *
 * `client` and `endpoint` must be valid. `options_json` may be null.
 */
struct CapellaResult capella_animecix_client_request(struct CapellaAnimeciXClient *client,
                                                     const char *endpoint,
                                                     const char *options_json);

/**
 * Connect and authenticate AnimeciX's live Socket.IO gateway.
 *
 * # Safety
 *
 * `client` must be live for this call.
 */
struct CapellaRealtimeResult capella_animecix_client_live_gateway(struct CapellaAnimeciXClient *client);

/**
 * Connect AnimeciX's gateway and join a live event. IDs are JSON scalars
 * (for example `"123"` or `"\"mongo-id\""`).
 *
 * # Safety
 *
 * `client` and both ID strings must be valid for this call.
 */
struct CapellaRealtimeResult capella_animecix_client_join_live(struct CapellaAnimeciXClient *client,
                                                               const char *event_id_json,
                                                               const char *translator_id_json);

/**
 * Search AnimeciX. Returns a JSON array of exact-resolution candidates.
 *
 * # Safety
 *
 * `client` must be live and `query` must point to valid, NUL-terminated UTF-8
 * for the duration of this call.
 */
struct CapellaResult capella_animecix_client_search(struct CapellaAnimeciXClient *client,
                                                    const char *query,
                                                    uint32_t limit);

/**
 * Resolve a title by exact MAL ID. Returns a JSON object or JSON `null`.
 *
 * # Safety
 *
 * `client` must be live and `query` must point to valid, NUL-terminated UTF-8
 * for the duration of this call.
 */
struct CapellaResult capella_animecix_client_resolve_mal_id(struct CapellaAnimeciXClient *client,
                                                            const char *query,
                                                            int64_t mal_id);

/**
 * Return AnimeciX translator templates as a JSON array.
 *
 * # Safety
 *
 * `client` must be a live AnimeciX client pointer for this call.
 */
struct CapellaResult capella_animecix_client_translators(struct CapellaAnimeciXClient *client);

/**
 * Import a TMDB title. `media_type` must be `series` or `movies`.
 *
 * # Safety
 *
 * `client` must be live and both string pointers must contain valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_animecix_client_import_tmdb(struct CapellaAnimeciXClient *client,
                                                         const char *tmdb_id,
                                                         const char *media_type);

/**
 * Publish mixed multishare from a camelCase shared-video JSON object:
 * `{ "extra": string, "url": string, "template": number,
 *    "titleId": number, "seasonNum"?: number, "episodeNum"?: number,
 *    "name"?: string, "thumbnail"?: string, "quality"?: string,
 *    "language"?: string, "category"?: string, "order"?: number,
 *    "machineTranslate"?: bool, "hardcode"?: bool,
 *    "title"?: { "name": string, "poster"?: string } }`.
 *
 * # Safety
 *
 * `client` must be live and `payload_json` must contain valid, NUL-terminated
 * UTF-8 for the duration of this call.
 */
struct CapellaResult capella_animecix_client_publish_multishare(struct CapellaAnimeciXClient *client,
                                                                const char *payload_json);

/**
 * Publish multiple links. `request_json` is
 * `{ "payload": <shared-video object>, "links": [string, ...] }`.
 *
 * # Safety
 *
 * `client` must be live and `request_json` must contain valid, NUL-terminated
 * UTF-8 for the duration of this call.
 */
struct CapellaResult capella_animecix_client_publish_multiple(struct CapellaAnimeciXClient *client,
                                                              const char *request_json);

/**
 * Create an anonymous Anizm client when both arguments are null, or an
 * authenticated client when both are valid strings.
 *
 * # Safety
 *
 * Every non-null argument must point to valid, NUL-terminated UTF-8 for the
 * duration of this call.
 */
struct CapellaAnizmClientResult capella_anizm_client_new(const char *email, const char *password);

/**
 * Release an Anizm client. Passing null is allowed.
 *
 * # Safety
 *
 * A non-null pointer must have been returned by `capella_anizm_client_new`,
 * must not already have been freed, and must not be in use by another call.
 */
void capella_anizm_client_free(struct CapellaAnizmClient *client);

/**
 * Authenticate an Anizm client. Returns the JSON literal `null` on success.
 *
 * # Safety
 *
 * `client` must be a live Anizm client pointer for the duration of this call.
 */
struct CapellaResult capella_anizm_client_authenticate(struct CapellaAnizmClient *client);

/**
 * Return the complete Anizm HTTP endpoint catalog as JSON.
 *
 * # Safety
 *
 * `client` must be live for this call.
 */
struct CapellaResult capella_anizm_client_endpoints(struct CapellaAnizmClient *client);

/**
 * Execute any Anizm catalog endpoint.
 *
 * # Safety
 *
 * `client` and `endpoint` must be valid. `options_json` may be null.
 */
struct CapellaResult capella_anizm_client_request(struct CapellaAnizmClient *client,
                                                  const char *endpoint,
                                                  const char *options_json);

/**
 * Search Anizm and return a JSON search-page object. `page` is one-based.
 *
 * # Safety
 *
 * `client` must be live and `query` must point to valid, NUL-terminated UTF-8
 * for the duration of this call.
 */
struct CapellaResult capella_anizm_client_search(struct CapellaAnizmClient *client,
                                                 const char *query,
                                                 uint32_t page);

/**
 * Return the authenticated account's anime and fansub selectors as JSON.
 *
 * # Safety
 *
 * `client` must be a live Anizm client pointer for the duration of this call.
 */
struct CapellaResult capella_anizm_client_publishing_catalog(struct CapellaAnizmClient *client);

/**
 * Return existing episode selector options for an anime as JSON.
 *
 * # Safety
 *
 * `client` must be a live Anizm client pointer for the duration of this call.
 */
struct CapellaResult capella_anizm_client_episodes_for_anime(struct CapellaAnizmClient *client,
                                                             uint64_t anime_id);

/**
 * Return translation/fansub relation options for an episode as JSON.
 *
 * # Safety
 *
 * `client` must be a live Anizm client pointer for the duration of this call.
 */
struct CapellaResult capella_anizm_client_translation_relations(struct CapellaAnizmClient *client,
                                                                uint64_t anime_id,
                                                                uint64_t episode_id);

/**
 * Import a MAL entry. The result distinguishes a new import from HTTP 409
 * for an existing anime.
 *
 * # Safety
 *
 * `client` must be live and `turkish_summary` must point to valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_anizm_client_import_anime(struct CapellaAnizmClient *client,
                                                       uint64_t mal_id,
                                                       const char *turkish_summary);

/**
 * Create an Anizm episode from a camelCase JSON request:
 * `{ "animeId": number, "number": string, "episodeType": string,
 *    "hidden"?: bool, "titleSuffix"?: string, "translator": string,
 *    "encoder": string, "fansubId": number, "bluray"?: bool }`.
 *
 * # Safety
 *
 * `client` must be live and `request_json` must point to valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_anizm_client_add_episode(struct CapellaAnizmClient *client,
                                                      const char *request_json);

/**
 * Add an Anizm translation relation from a camelCase JSON request:
 * `{ "animeId": number, "episodeId": number, "translator": string,
 *    "fansubId": number, "encoder": string, "bluray"?: bool }`.
 *
 * # Safety
 *
 * `client` must be live and `request_json` must point to valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_anizm_client_add_translation(struct CapellaAnizmClient *client,
                                                          const char *request_json);

/**
 * Add an Anizm player/video from a camelCase JSON request:
 * `{ "animeId": number, "episodeId": number, "translationId": number,
 *    "embed": string, "uploaderIdentifier"?: string }`.
 *
 * # Safety
 *
 * `client` must be live and `request_json` must point to valid,
 * NUL-terminated UTF-8 for the duration of this call.
 */
struct CapellaResult capella_anizm_client_add_video(struct CapellaAnizmClient *client,
                                                    const char *request_json);

/**
 * Receive one real-time event as JSON. Returns JSON `null` on timeout or
 * clean close; `timeout_ms == 0` waits indefinitely.
 *
 * # Safety
 *
 * `connection` must be a live real-time handle for this call.
 */
struct CapellaResult capella_realtime_next(struct CapellaRealtime *connection, uint64_t timeout_ms);

/**
 * Emit a Socket.IO event. `args_json` is a JSON positional-argument array and
 * may be null for no arguments.
 *
 * # Safety
 *
 * `connection` and `event` must be valid; `args_json` may be null.
 */
struct CapellaResult capella_realtime_emit(struct CapellaRealtime *connection,
                                           const char *event,
                                           const char *args_json);

/**
 * Send one raw JSON WebSocket frame.
 *
 * # Safety
 *
 * `connection` and `value_json` must be valid for this call.
 */
struct CapellaResult capella_realtime_send_json(struct CapellaRealtime *connection,
                                                const char *value_json);

/**
 * Send one raw WebSocket text frame.
 *
 * # Safety
 *
 * `connection` and `text` must be valid for this call.
 */
struct CapellaResult capella_realtime_send_text(struct CapellaRealtime *connection,
                                                const char *text);

/**
 * Send one raw binary WebSocket frame.
 *
 * # Safety
 *
 * `connection` must be live. If `length` is non-zero, `data` must point to at
 * least `length` readable bytes for this call.
 */
struct CapellaResult capella_realtime_send_binary(struct CapellaRealtime *connection,
                                                  const uint8_t *data,
                                                  size_t length);

/**
 * Close a real-time connection.
 *
 * # Safety
 *
 * `connection` must be live for this call.
 */
struct CapellaResult capella_realtime_close(struct CapellaRealtime *connection);

/**
 * Release a real-time handle. Passing null is allowed.
 *
 * # Safety
 *
 * A non-null pointer must have been returned by a Capella real-time connect
 * function and must not already have been freed.
 */
void capella_realtime_free(struct CapellaRealtime *connection);

/**
 * Release a string returned in `CapellaResult` or either client-result type.
 * Passing null is allowed.
 *
 * # Safety
 *
 * A non-null pointer must be an owned string returned by Capella and must not
 * already have been freed.
 */
void capella_string_free(char *value);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* CAPELLA_H */
