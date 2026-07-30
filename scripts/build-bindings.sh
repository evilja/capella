#!/usr/bin/env bash
set -euo pipefail

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
DIST="$ROOT/dist"
TARGET_DIR=${CARGO_TARGET_DIR:-"$ROOT/target"}
PROFILE_DIR="$TARGET_DIR/release"

command -v cargo >/dev/null 2>&1 || {
  echo "error: cargo is required" >&2
  exit 1
}
command -v node >/dev/null 2>&1 || {
  echo "error: Node.js is required for the N-API smoke check" >&2
  exit 1
}

rm -rf "$DIST"
mkdir -p "$DIST/c/include" "$DIST/c/lib" "$DIST/js"

cargo build \
  --manifest-path "$ROOT/Cargo.toml" \
  --locked \
  --release \
  -p capella-c \
  -p capella-node

case "$(uname -s)" in
  Linux*)
    C_DYNAMIC="$PROFILE_DIR/libcapella_c.so"
    NODE_DYNAMIC="$PROFILE_DIR/libcapella_node.so"
    ;;
  Darwin*)
    C_DYNAMIC="$PROFILE_DIR/libcapella_c.dylib"
    NODE_DYNAMIC="$PROFILE_DIR/libcapella_node.dylib"
    ;;
  MINGW*|MSYS*|CYGWIN*)
    C_DYNAMIC="$PROFILE_DIR/capella_c.dll"
    NODE_DYNAMIC="$PROFILE_DIR/capella_node.dll"
    ;;
  *)
    echo "error: unsupported host platform $(uname -s)" >&2
    exit 1
    ;;
esac

cp "$ROOT/bindings/c/include/capella.h" "$DIST/c/include/capella.h"
cp "$C_DYNAMIC" "$DIST/c/lib/"
if [ -f "$PROFILE_DIR/libcapella_c.a" ]; then
  cp "$PROFILE_DIR/libcapella_c.a" "$DIST/c/lib/"
elif [ -f "$PROFILE_DIR/capella_c.lib" ]; then
  cp "$PROFILE_DIR/capella_c.lib" "$DIST/c/lib/"
fi

cp "$NODE_DYNAMIC" "$DIST/js/capella.node"
cp "$ROOT/bindings/node/index.js" "$DIST/js/index.js"
cp "$ROOT/bindings/node/index.d.ts" "$DIST/js/index.d.ts"
cp "$ROOT/bindings/node/package.json" "$DIST/js/package.json"
cp "$ROOT/bindings/c/README.md" "$DIST/c/README.md"
cp "$ROOT/LICENSE" "$DIST/c/LICENSE"
cp "$ROOT/LICENSE" "$DIST/js/LICENSE"

node - "$DIST/js" <<'NODE'
const binding = require(process.argv[2])
if (typeof binding.OpenAnimeClient !== 'function') {
  throw new Error('OpenAnimeClient export is missing')
}
if (typeof binding.AnimeciXClient !== 'function') {
  throw new Error('AnimeciXClient export is missing')
}
for (const method of [
  'authenticate', 'endpoints', 'request', 'liveGateway', 'joinLive',
  'search', 'resolveMalId', 'translators', 'importTmdb',
  'publishMultishare', 'publishMultiple',
]) {
  if (typeof binding.AnimeciXClient.prototype[method] !== 'function') {
    throw new Error(`AnimeciX ${method} export is missing`)
  }
}
if (typeof binding.AnizmClient !== 'function') {
  throw new Error('AnizmClient export is missing')
}
for (const method of [
  'authenticate', 'endpoints', 'request', 'search', 'publishingCatalog', 'episodesForAnime',
  'translationRelations', 'importAnime', 'addEpisode', 'addTranslation',
  'addVideo',
]) {
  if (typeof binding.AnizmClient.prototype[method] !== 'function') {
    throw new Error(`Anizm ${method} export is missing`)
  }
}
if (typeof binding.gatewayToken !== 'function') {
  throw new Error('gatewayToken export is missing')
}
for (const method of [
  'endpoints', 'request', 'streamEndpoint', 'latestEpisodeGateway', 'watchTogether',
  'createWatchTogether', 'joinWatchTogether', 'notificationStream', 'aiSearchStream',
  'publicFansubs', 'availableFansubs', 'currentUser', 'fansub',
  'createFansub', 'updateFansub', 'fansubMembers', 'addFansubMember',
  'updateFansubMemberRole', 'removeFansubMember', 'season', 'episode',
  'deleteEpisodeSource', 'uploadAssSubtitle', 'assSubtitle',
]) {
  if (typeof binding.OpenAnimeClient.prototype[method] !== 'function') {
    throw new Error(`${method} export is missing`)
  }
}
if (typeof binding.RealtimeConnection !== 'function') {
  throw new Error('RealtimeConnection export is missing')
}
if (new binding.AnimeciXClient('').endpoints().length < 300) {
  throw new Error('AnimeciX endpoint catalog is incomplete')
}
if (new binding.AnizmClient().endpoints().length < 100) {
  throw new Error('Anizm endpoint catalog is incomplete')
}
if (new binding.OpenAnimeClient().endpoints().length < 100) {
  throw new Error('OpenAnime endpoint catalog is incomplete')
}
if (binding.detectPlayerProvider('https://drive.google.com/file/d/example') !== 7) {
  throw new Error('provider detection smoke check failed')
}
if (!binding.gatewayToken('binding-smoke-test')) {
  throw new Error('Vanguard binding smoke check failed')
}
NODE

if command -v cc >/dev/null 2>&1; then
  TMP_DIR=$(mktemp -d)
  trap 'rm -rf "$TMP_DIR"' EXIT
  cat >"$TMP_DIR/header-smoke.c" <<'C'
#include "capella.h"

int main(void) {
    const char *version = capella_version();
    return version == 0;
}
C
  cc -std=c11 -Wall -Wextra -Werror \
    -I"$DIST/c/include" \
    -c "$TMP_DIR/header-smoke.c" \
    -o "$TMP_DIR/header-smoke.o"
fi

printf 'C bindings:  %s\n' "$DIST/c"
printf 'JS bindings: %s\n' "$DIST/js"
