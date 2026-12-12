pub mod animecix;
pub mod anisub;
pub mod anizm;
pub mod http;
pub mod hyperkira;
pub mod openanime;
pub mod realtime;
pub mod vanp;

/// The browser identity sent by clients whose site sits behind a Cloudflare
/// rule that turns away non-browser clients. It matches the Chrome on Linux
/// that the Vanguard runtime reports as `navigator.userAgent`, so an
/// OpenAnime gateway proof and the requests carrying it describe the same
/// browser.
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/137.0.0.0 Safari/537.36";

pub use http::{
    EndpointAuth, EndpointBody, EndpointOptions, EndpointResponse, EndpointSpec, HttpMethod,
    RequestEncoding, ResponseHint, UploadFile,
};
