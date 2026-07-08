//! Runtime settings. Port of `uiautomator2/settings.py`.

/// Tunable client behavior. Defaults match the Python library.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Default wait timeout in seconds (`wait_timeout`).
    pub wait_timeout: f64,
    /// Log xpath debugging (`xpath_debug`).
    pub xpath_debug: bool,
    /// Pre/post operation delay in seconds (`operation_delay`).
    pub operation_delay: (f64, f64),
    /// Operations the delay applies to (`operation_delay_methods`).
    pub operation_delay_methods: Vec<String>,
    /// Return a blank screenshot instead of erroring (`fallback_to_blank_screenshot`).
    pub fallback_to_blank_screenshot: bool,
    /// Max hierarchy dump depth (`max_depth`).
    pub max_depth: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            wait_timeout: 20.0,
            xpath_debug: false,
            operation_delay: (0.0, 0.0),
            operation_delay_methods: vec!["click".into(), "swipe".into()],
            fallback_to_blank_screenshot: false,
            max_depth: 50,
        }
    }
}
