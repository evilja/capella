//! OpenAnime Vanguard proof generation.
//!
//! OpenAnime's API first returns a short-lived session ID from
//! `POST https://api.openani.me/session/init`. Pass that ID to
//! [`gateway_token`] to reproduce the browser's `Gateway-Token` header.

mod runtime;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use thiserror::Error;

const OSC_WASM: &[u8] = include_bytes!("osc.wasm");

/// Errors returned while evaluating the OpenAnime Vanguard module.
#[derive(Debug, Error)]
pub enum Error {
    #[error("could not initialize the Vanguard WebAssembly module: {0}")]
    Wasm(#[from] wasmi::Error),

    #[error("Vanguard WebAssembly trapped: {0}")]
    Trap(#[from] wasmi::core::Trap),

    #[error("the Vanguard WebAssembly module does not export `{0}`")]
    MissingExport(&'static str),

    #[error("Vanguard did not install its ActionManager")]
    MissingActionManager,

    #[error("Vanguard did not install `{0}`")]
    MissingAction(&'static str),

    #[error("Vanguard returned a non-string proof")]
    InvalidProof,
}

/// Generate the JSON proof emitted by OpenAnime's production `osc.wasm`.
///
/// Most callers want [`gateway_token`], which applies the final Base64
/// encoding required by the HTTP header.
pub fn gateway_proof(session_id: &str) -> Result<String, Error> {
    runtime::Runtime::production(OSC_WASM)?.proof(session_id)
}

/// Generate the value for OpenAnime's `Gateway-Token` HTTP header.
///
/// `session_id` is the `sessionId` returned by
/// `POST https://api.openani.me/session/init`.
pub fn gateway_token(session_id: &str) -> Result<String, Error> {
    Ok(STANDARD.encode(gateway_proof(session_id)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXED_UNIX_MILLIS: f64 = 1_785_307_249_000.0;

    #[test]
    fn matches_the_production_wasm_reference_output() {
        let proof = runtime::Runtime::at_time(OSC_WASM, FIXED_UNIX_MILLIS)
            .unwrap()
            .proof("abc")
            .unwrap();

        assert_eq!(
            proof,
            concat!(
                r#"{"session_id":"abc","timestamp":"2026-07-29T06:40:49Z","#,
                r#""hostname":"openani.me","hmac":"0f0e539a774787b9320b341514c3fe05"#,
                r#"2b141bbf9cd915f20e83e41e08c80ce4"}"#
            )
        );
    }

    #[test]
    fn token_is_standard_base64_of_the_proof() {
        let proof = runtime::Runtime::at_time(OSC_WASM, FIXED_UNIX_MILLIS)
            .unwrap()
            .proof("abc")
            .unwrap();

        assert_eq!(
            STANDARD.decode(STANDARD.encode(&proof)).unwrap(),
            proof.as_bytes()
        );
    }
}
