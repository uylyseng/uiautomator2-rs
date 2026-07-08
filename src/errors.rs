//! Error types. Port of `uiautomator2/exceptions.py`.
//!
//! The Python hierarchy is two-rooted (`DeviceError`, `RPCError`); here it is a
//! single flat enum whose variants mirror the leaf exception classes.

/// Crate result alias.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Underlying adb-layer error (from the `adbutils` crate).
    #[error(transparent)]
    Adb(#[from] adbutils::AdbError),

    // ---- DeviceError branch ----
    #[error("adb shell error: {0}")]
    AdbShell(String),
    #[error("connect error: {0}")]
    Connect(String),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("HTTP timeout: {0}")]
    HttpTimeout(String),
    #[error("adb broadcast error: {0}")]
    AdbBroadcast(String),
    #[error("input IME error: {0}")]
    InputIme(String),

    // ---- UiAutomationError sub-branch ----
    #[error("UiAutomation not connected: {0}")]
    UiAutomationNotConnected(String),
    #[error("inject permission error: {0}")]
    InjectPermission(String),
    #[error("APK signature error: {0}")]
    ApkSignature(String),
    #[error("launch UiAutomation error: {0}")]
    LaunchUiAutomation(String),
    #[error("accessibility service already registered: {0}")]
    AccessibilityServiceAlreadyRegistered(String),

    // ---- RPCError branch ----
    #[error("RPC unknown error: {message}")]
    RpcUnknown {
        message: String,
        /// Server stacktrace (`error.data`), if any.
        data: Option<String>,
    },
    #[error("RPC invalid error: {0}")]
    RpcInvalid(String),
    #[error("hierarchy empty: {0}")]
    HierarchyEmpty(String),
    #[error("RPC stack overflow: {0}")]
    RpcStackOverflow(String),

    // ---- NormalError sub-branch ----
    #[error("xpath element not found: {0}")]
    XPathElementNotFound(String),
    #[error("session broken: {0}")]
    SessionBroken(String),
    #[error("UiObject not found: {0}")]
    UiObjectNotFound(String),
    #[error("app not found: {0}")]
    AppNotFound(String),

    // ---- plumbing ----
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
