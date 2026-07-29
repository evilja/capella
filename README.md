# the-way-in

The Way In is a Rust client for common fansubbing websites and bindings for
other languages. The main logic is implemented in Rust and includes the
anti-scraping handshakes needed by supported services.

## OpenAnime Vanguard

`vanp` evaluates OpenAnime's production TinyGo WebAssembly module with a small
native Rust host. It does not require Node.js or a browser.

```rust
let session_id = "..."; // Returned by POST /session/init
let token = the_way_in::vanp::gateway_token(session_id)?;

// Add `token` as the `Gateway-Token` request header.
```

The bundled module is the `osc.wasm` deployed by OpenAnime on 2026-07-29.
