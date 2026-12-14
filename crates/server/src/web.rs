//! The fill page and its assets, embedded into the binary from `web/`.

/// Every embedded asset with its content type. Served under `/assets/{name}`.
pub const ASSETS: &[(&str, &str, &str)] = &[
    ("app.js", "text/javascript; charset=utf-8", include_str!("../../../web/app.js")),
    ("crypto.js", "text/javascript; charset=utf-8", include_str!("../../../web/crypto.js")),
    ("dotenv.js", "text/javascript; charset=utf-8", include_str!("../../../web/dotenv.js")),
    ("app.css", "text/css; charset=utf-8", include_str!("../../../web/app.css")),
];

pub const INDEX: &str = include_str!("../../../web/index.html");

/// Budget for everything the page loads, in bytes.
pub const BUDGET: usize = 30 * 1024;

pub fn asset(name: &str) -> Option<(&'static str, &'static str)> {
    ASSETS.iter().find(|(n, _, _)| *n == name).map(|(_, ty, body)| (*ty, *body))
}

pub fn total_size() -> usize {
    INDEX.len() + ASSETS.iter().map(|(_, _, body)| body.len()).sum::<usize>()
}
