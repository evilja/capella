# capella

Capella is a Rust client for common fansubbing websites and bindings for
other languages. The main logic is implemented in Rust and includes the
anti-scraping handshakes needed by supported services.

## Complete endpoint API

AnimeciX, Anizm, and OpenAnime expose complete catalogs generated from local,
intentionally ignored references: `ACIX_API.md`, `ANIZM_API.md`, and
`OPENANI_API.md`. The catalogs currently
contain 338, 106, and 122 effective HTTP method/route pairs respectively. Each client
provides `endpoint_catalog()` and `request_endpoint()`, while preserving the
existing typed convenience methods:

```rust,no_run
use std::collections::BTreeMap;
use capella::{EndpointOptions, openanime::OpenAnimeClient};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let client = OpenAnimeClient::new()?;
let options = EndpointOptions {
    path_params: BTreeMap::from([("slug".into(), "frieren".into())]),
    ..EndpointOptions::default()
};
let response = client
    .request_endpoint("GET /anime/{slug}", &options)
    .await?;
println!("{}: {:?}", response.status, response.body);
# Ok(())
# }
```

`EndpointOptions` supports encoded path parameters, repeated query fields,
JSON, URL-encoded forms, multipart files (portable Base64 content), raw binary
bodies, response-format/timeout overrides, referers, and explicitly allowed
error statuses. Catalog authentication metadata selects AnimeciX bearer/session/XSRF,
Anizm Laravel session/CSRF, or OpenAnime Vanguard/user-token behavior.
Authentication retries remain centralized in each client.

The complete real-time surface uses `realtime::Connection`: raw WebSocket,
Engine.IO 4/Socket.IO event emission, and SSE event queues. AnimeciX provides
`live_gateway`/`join_live`; OpenAnime provides `latest_episode_gateway`,
`watch_together`, `notification_stream`, and `ai_search_stream`. Generic
`emit`, `send_json`, and `next` methods cover all documented service events.

## AnimeciX client

`animecix::AnimeciXClient` includes Pandora's exercised typed AnimeciX integration:
personal bearer authorization, Express login sessions, percent-decoded XSRF
headers, exact MAL-ID resolution, TMDB import, translator templates, mixed
multishare, and newline-list multiple publishing. Rejected sessions are
recreated and retried once.

```rust,no_run
use capella::animecix::{AnimeciXClient, VideoPayload};

# async fn publish() -> Result<(), capella::animecix::Error> {
let client = AnimeciXClient::with_credentials(
    std::env::var("ACIX_TOKEN").unwrap(),
    std::env::var("ANIMECIX_EMAIL").unwrap(),
    std::env::var("ANIMECIX_PASSWORD").unwrap(),
)?;
let title = client
    .resolve_mal_id("Sousou no Frieren", 52991)
    .await?
    .expect("exact AnimeciX title");
let payload = VideoPayload::new(
    "Translator & Editor",
    "https://drive.google.com/file/d/example/view",
    218,
    title.acix_id,
    Some(1),
    Some(7),
);
let response = client.publish_multishare(&payload).await?;
println!("{}: {}", response.status, response.body);
# Ok(())
# }
```

Capella keeps session tokens in memory and never reads or writes Pandora's
configuration or session-cache files. Applications can import/export protected
session values with `with_session` and `session_tokens`. Publishing mutations
are covered by payload tests but are not invoked by live probes. Run the
non-mutating probe with:

```text
ACIX_TOKEN=... ANIMECIX_EMAIL=... ANIMECIX_PASSWORD=... \
  cargo run --example animecix_probe
```

## AniSub client

`anisub::AniSub` ports Pandora's AniSub integration. It searches the public
anime catalog, resolves title matches to AniList media IDs, and uploads ZIP
archives containing ASS subtitles with AniSub's authenticated multipart
contract.

```rust,no_run
use capella::anisub::{AniSub, DEFAULT_FPS};

# async fn upload(zip_bytes: Vec<u8>) -> Result<(), capella::anisub::Error> {
let client = AniSub::new(std::env::var("ANISUB_TOKEN").unwrap())?;
let anime = client
    .resolve_anilist("Sousou no Frieren")
    .await?
    .expect("AniSub catalog match");
let uploaded = client
    .upload_subtitle(
        zip_bytes,
        "frieren-07.zip",
        anime.media_id,
        "Frieren - 07",
        7,
        "Translator",
        DEFAULT_FPS,
    )
    .await?;
println!("{}: {}", uploaded.subtitle_id, uploaded.filename);
# Ok(())
# }
```

## Hyperkira client

`hyperkira::AkiraClient` is the typed Hyperkira/Akira REST client from Pandora.
It covers public settings, authentication, catalogs, ratings, comments,
history, and watchlists, plus administrative anime/episode publishing, crew,
announcements, moderation, invite codes, webhooks, and API keys. Construct it
with the deployment origin; Capella normalizes the URL to its `/api` base.

```rust,no_run
use capella::hyperkira::{AkiraClient, EpisodeCreate};

# async fn publish() -> Result<(), capella::hyperkira::AkiraError> {
let client = AkiraClient::with_bearer(
    "https://akira.example",
    std::env::var("AKIRA_TOKEN").unwrap(),
)?;
let response = client
    .create_episode(
        "sousou-no-frieren",
        &EpisodeCreate {
            episode_number: 7.0,
            title: Some("Like a Fairy Tale".to_owned()),
            player_embed_url: Some("https://video.example/embed/7".to_owned()),
            goindex_url: None,
            comments_enabled: true,
            released_at: None,
            links: Vec::new(),
            staff_credits: Vec::new(),
            source: "admin".to_owned(),
            skip_webhook: false,
        },
    )
    .await?;
println!("duplicate release: {}", response.duplicate_release);
# Ok(())
# }
```

## Anizm client

`anizm::AnizmClient` implements Anizm's complete Laravel website/session contract rather
than pretending it is a stable REST API. It uses browser-compatible HTTP/2,
keeps cookies and CSRF tokens synchronized, retries an expired login once, and
serializes the stateful `FanEkle`/`VideoEkle` fragment workflows so concurrent
callers cannot corrupt their shared server-side selection state.

```rust,no_run
use capella::anizm::{AnizmClient, VideoCreate};

# async fn publish() -> Result<(), capella::anizm::Error> {
let client = AnizmClient::with_credentials(
    std::env::var("ANIZM_EMAIL").unwrap(),
    std::env::var("ANIZM_PASSWORD").unwrap(),
)?;

let catalog = client.publishing_catalog().await?;
let anime = &catalog.anime[0];
let episodes = client.episodes_for_anime(anime.id).await?;
let episode = &episodes[0];
let relations = client.translation_relations(anime.id, episode.id).await?;

let response = client
    .add_video(&VideoCreate {
        anime_id: anime.id,
        episode_id: episode.id,
        translation_id: relations[0].id,
        embed: "https://video.example/embed/id".to_owned(),
        uploader_identifier: None,
    })
    .await?;
println!("{}: {}", response.status, response.body);
# Ok(())
# }
```

The focused client also exposes public search, MAL import, episode creation,
and fansub/translation creation. Anizm mutation bodies are returned as text
because production responses vary between HTML fragments, Turkish text, and
JSON. Mutations are not exercised by automated or live smoke tests. Run the
non-mutating authenticated probe with:

```text
ANIZM_EMAIL=... ANIZM_PASSWORD=... cargo run --example anizm_probe
```

The Anizm edge rejects HTTP/1.1 for these requests in the current deployment.
Capella therefore enables native-TLS ALPN and HTTP/2 for this client; the
OpenAnime client explicitly remains on rustls.

## OpenAnime client

`openanime::OpenAnimeClient` is an async, cloneable client for the complete API,
catalog lookup, and episode-source publishing. It automatically:

- creates and rotates Vanguard sessions;
- generates a fresh `Gateway-Token` proof for each request;
- logs in with the raw OpenAnime access-token authorization scheme;
- refreshes an expired access token and falls back to a fresh login;
- resolves an exact OpenAnime entry from a MyAnimeList ID; and
- publishes documented player payloads, including Google Drive resolution
  flags.

Resolving by MAL ID uses Jikan to obtain title aliases, searches OpenAnime,
and verifies the exact `malID` on each candidate's detail response. If the
caller already has a title—as `pandora-toolchain` does—use
`resolve_mal_id_with_title` or `publish_episode_by_mal_id_with_title` to avoid
the Jikan request.

```rust,no_run
use capella::openanime::{
    EpisodeSource, OpenAnimeClient, Player, Resolutions,
};

# async fn publish() -> Result<(), capella::openanime::Error> {
let client = OpenAnimeClient::with_credentials(
    std::env::var("OPENANIME_EMAIL").unwrap(),
    std::env::var("OPENANIME_PASSWORD").unwrap(),
)?;

// Pandora already stores both of these fields in channel meta.toml.
let anime = client
    .resolve_mal_id_with_title(52991, "Sousou no Frieren")
    .await?;

let player = Player::google_drive(
    "https://drive.google.com/file/d/example/view",
    Resolutions::hd(),
)?;
let source = EpisodeSource::new("fansub-secure-name", player)?
    .contributors("Translator / editor credits");

let response = client
    .publish_episode(&anime.slug, 1, 7, &source)
    .await?;
# Ok(())
# }
```

Other documented providers use `Player::new(PlayerProvider::LuluStream, url)`
(or Videa, RubyVid, DailyMotion, and Everything). Deployment-specific adapter
numbers remain available through `PlayerProvider::Adapter(1..=13)`, and
`Player::with_extra(serde_json::Value)` allows server fields added after this
crate release.

Publishing workflows can inspect before mutating with `season`, `episode`,
`public_fansubs`, and `available_fansubs`. Source cleanup and subtitle handling
are provided by `delete_episode_source`, `upload_ass_subtitle`, and
`ass_subtitle`. Account/fansub operations include `current_user`, `fansub`,
`create_fansub`, `update_fansub`, and member list/add/role/remove methods.
Variable production payloads are returned as `serde_json::Value`; typed
`Fansub` records retain their complete response in `raw`.

For non-mutating live checks:

```text
cargo run --example resolve -- 52991
OPENANIME_EMAIL=... OPENANIME_PASSWORD=... cargo run --example authenticate
```

`pandora-toolchain` can consume a local checkout without a wrapper crate:

```toml
capella = { path = "../capella" }
```

Its existing Tokio runtime and reqwest 0.12 dependency are compatible with
this client. OpenAnime credentials currently stored under `openanime_email`
and `openanime_password` can be passed directly to
`OpenAnimeClient::with_credentials`; Capella does not read Pandora's config
files itself.

## Node.js and C bindings

Generate optimized native bindings for the current host with one command:

```text
./scripts/build-bindings.sh
```

The script uses pinned Cargo dependencies, so no global binding generator is
needed. It builds both thin adapter crates, generates the C header with
cbindgen, packages the N-API addon, and runs Node/header smoke checks. Outputs
are recreated under:

- `dist/js/` — loadable Node package with `capella.node`, `index.js`, and
  TypeScript declarations;
- `dist/c/` — generated `include/capella.h`, shared library, static library
  when supported, and C usage documentation.

```js
const { OpenAnimeClient } = require('./dist/js')

const client = new OpenAnimeClient() // or pass email and password
const anime = await client.resolveMalId(52991, 'Sousou no Frieren')
console.log(anime.slug)
```

The Node methods are Promise-based and call the async Rust clients directly;
`OpenAnimeClient`, `AnimeciXClient`, `AnizmClient`, and `RealtimeConnection`
are exported. Every service client exposes `endpoints()` and `request()` for
its full HTTP catalog. The C ABI offers equivalent `*_endpoints` and
`*_request` functions plus an opaque `CapellaRealtime` event handle. It is
synchronous and gives every service/real-time handle a private Tokio runtime.
See `bindings/c/README.md` for ownership and publishing examples.

## OpenAnime Vanguard

`vanp` evaluates OpenAnime's production TinyGo WebAssembly module with a small
native Rust host. It does not require Node.js or a browser.

```rust
let session_id = "..."; // Returned by POST /session/init
let token = capella::vanp::gateway_token(session_id)?;

// Add `token` as the `Gateway-Token` request header.
# Ok::<(), capella::vanp::Error>(())
```

The bundled module is the `osc.wasm` deployed by OpenAnime on 2026-07-29.

## License

Capella is licensed under the GNU General Public License, version 3 or later.
See [LICENSE](LICENSE) for the full license text.
