//! Extensions. Port of `uiautomator2/ext/` (perf, info, htmlreport).
//!
//! Chart rendering (`ext/perf`'s matplotlib output) and the phone-model lookup
//! table (`ext/info/conf.py`) are deferred; the shell-parsing collectors and the
//! metadata accessors are ported here. Requires the `ext` feature.

pub mod htmlreport;
pub mod info;
pub mod perf;

pub(crate) fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
