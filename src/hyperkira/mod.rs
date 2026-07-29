//! Typed asynchronous client for the Hyperkira/Akira REST API.
//!
//! The client includes public catalog and account routes as well as the full
//! administrative anime, episode, crew, announcement, moderation, webhook,
//! invite-code, and API-key surface ported from Pandora.

mod client;
pub mod core;
mod defaults;
mod error;
mod queries;
mod types;

pub use client::AkiraClient;
pub use error::{AkiraError, AkiraResult};
pub use queries::*;
pub use types::*;
