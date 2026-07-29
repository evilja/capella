//! Async client for AniSub's public anime search and authenticated subtitle
//! upload API.

pub mod core;

pub use core::{AniSub, AniSubBuilder, AnimeMatch, DEFAULT_FPS, Error, UploadResult};
