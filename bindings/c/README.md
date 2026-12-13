# Capella C binding

The C binding is a synchronous ABI over Capella's async Rust client. Each
opaque `CapellaClient` owns a private Tokio runtime. Functions return either a
UTF-8 `data` pointer or a UTF-8 `error` pointer; release either with
`capella_string_free`.

```c
#include <stdint.h>
#include <stdio.h>
#include "capella.h"

int main(void) {
    CapellaClientResult created = capella_client_new(NULL, NULL);
    if (created.error != NULL) {
        fprintf(stderr, "%s\n", created.error);
        capella_string_free(created.error);
        return 1;
    }

    CapellaResult result = capella_client_resolve_mal_id(
        created.client,
        UINT64_C(52991),
        "Sousou no Frieren"
    );
    int failed = result.error != NULL;
    if (failed) {
        fprintf(stderr, "%s\n", result.error);
        capella_string_free(result.error);
    } else {
        puts(result.data);
        capella_string_free(result.data);
    }

    capella_client_free(created.client);
    return failed;
}
```

Read-only safety checks are exposed as `capella_client_season`,
`capella_client_episode`, `capella_client_public_fansubs`, and
`capella_client_available_fansubs`. The generated header also documents ASS
subtitle, source deletion, current-user, fansub profile, and member-management
operations. Variable server payloads are returned as owned JSON strings.

Publishing accepts one JSON request so future OpenAnime player extras do not
require an ABI change:

```json
{
  "malId": 52991,
  "title": "Sousou no Frieren",
  "season": 1,
  "episode": 7,
  "source": {
    "fansubSecureName": "fansub-secure-name",
    "contributors": "Translator / editor",
    "playerNumber": 6,
    "url": "https://drive.google.com/file/d/example/view",
    "extra": {
      "resolutions": {
        "2160p": false,
        "1080p": true,
        "720p": true,
        "360p": false
      }
    }
  }
}
```

AnimeciX uses `CapellaAnimeciXClient`, created with a bearer token and optional
email/password credentials. Its search, exact MAL resolution, and translator
functions return JSON. TMDB import, multishare, and multiple publishing use the
same camelCase video payload fields documented in `capella.h`; multiple accepts
`{ "payload": {...}, "links": [...] }`. Capella holds the Express/XSRF session
in memory and refreshes rejected sessions once.

Anizm uses a separate authenticated handle created by
`capella_anizm_client_new`. Read-only discovery functions return JSON for
search pages, publishing selectors, episodes, and translation relations.
Publishing accepts camelCase JSON objects:

```json
{
  "animeId": 187,
  "episodeId": 57948,
  "translationId": 61236,
  "embed": "https://video.example/embed/id"
}
```

Pass this shape to `capella_anizm_client_add_video`. Episode and translation
request shapes are documented alongside their declarations in the generated
header. Mutation results are JSON objects containing numeric `status` and the
unstructured text/HTML `body` returned by Anizm.

## Complete endpoint and real-time APIs

Each service exposes its generated route catalog and one portable executor:

- `capella_client_endpoints` / `capella_client_request` (OpenAnime)
- `capella_animecix_client_endpoints` / `capella_animecix_client_request`
- `capella_anizm_client_endpoints` / `capella_anizm_client_request`

The endpoint key is the catalog's `key` field, such as
`GET /anime/{slug}`. The optional options JSON uses camelCase fields:
`pathParams`, `query`, `body`, `form`, `files`, `bodyBase64`, `contentType`,
`headers`, `auth`, `referer`, `response`, `timeoutMs`, and `allowStatus`. Multipart file
content is standard Base64. Responses preserve status, final URL, safe headers,
and a tagged JSON/text/Base64 body.

Real-time connect functions return `CapellaRealtimeResult`. Consume events
with `capella_realtime_next`, emit any documented Socket.IO event with
`capella_realtime_emit`, or send raw WebSocket JSON/text. Release the handle
with `capella_realtime_free`. A zero receive timeout waits indefinitely.

The caller must not free any client or real-time handle while another thread
is using it. All functions catch Rust panics before they reach C, but invalid
or already-freed pointers remain caller errors.
