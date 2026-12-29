//! Async Rust client for [uiautomator2](https://github.com/openatx/uiautomator2)
//! Android UI automation. Built on the `adbutils` crate.
//!
//! The high-level `Device` API (`d(text="OK").click()`) lands in M2; M1 provides
//! the transport ([`jsonrpc`]) and on-device server lifecycle ([`server::Server`]).

pub mod device;
pub mod display;
pub mod errors;
#[cfg(feature = "ext")]
pub mod ext;
#[cfg(feature = "image")]
pub mod image;
#[cfg(feature = "input")]
pub mod input;
pub mod jsonrpc;
pub mod proto;
#[cfg(feature = "screenrecord")]
pub mod screenrecord;
pub mod selector;
pub mod server;
pub mod session;
pub mod settings;
pub mod swipe;
pub mod uiobject;
#[cfg(feature = "xpath")]
pub mod watcher;
#[cfg(feature = "xpath")]
pub mod xpath;

pub use device::{
    connect_usb, connect_usb_with_timeout, Device, Touch, DEFAULT_TOUCH_MOVE_INTERVAL,
};
pub use display::{
    DisplayImePolicy, DisplayInfo, VirtualDisplayOptions, DEFAULT_VIRTUAL_DISPLAY_FLAGS,
    DISPLAY_FLAG_OWN_FOCUS, DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED, DISPLAY_FLAG_TRUSTED,
    VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH, VIRTUAL_DISPLAY_FLAG_ALWAYS_UNLOCKED,
    VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, VIRTUAL_DISPLAY_FLAG_CAN_SHOW_WITH_INSECURE_KEYGUARD,
    VIRTUAL_DISPLAY_FLAG_DESTROY_CONTENT_ON_REMOVAL, VIRTUAL_DISPLAY_FLAG_DEVICE_DISPLAY_GROUP,
    VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY, VIRTUAL_DISPLAY_FLAG_OWN_DISPLAY_GROUP,
    VIRTUAL_DISPLAY_FLAG_OWN_FOCUS, VIRTUAL_DISPLAY_FLAG_PRESENTATION, VIRTUAL_DISPLAY_FLAG_PUBLIC,
    VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT, VIRTUAL_DISPLAY_FLAG_SECURE,
    VIRTUAL_DISPLAY_FLAG_SHOULD_SHOW_SYSTEM_DECORATIONS,
    VIRTUAL_DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED, VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH,
    VIRTUAL_DISPLAY_FLAG_TOUCH_FEEDBACK_DISABLED, VIRTUAL_DISPLAY_FLAG_TRUSTED,
};
pub use errors::{Error, Result};
#[cfg(feature = "input")]
pub use input::EditorAction;
pub use proto::{Direction, DEFAULT_SERVER_PORT};
pub use selector::Selector;
pub use server::Server;
pub use session::Session;
pub use settings::Settings;
pub use uiobject::UiObject;
#[cfg(feature = "xpath")]
pub use watcher::Watcher;

use adbutils::AdbDevice;

/// Connect to a device (sole one, or by serial) and start the server.
/// Mirrors `u2.connect()`.
pub async fn connect(serial: Option<&str>) -> Result<Device> {
    connect_usb(serial).await
}

/// Connect to a device and start the server within `timeout`.
pub async fn connect_with_timeout(
    serial: Option<&str>,
    timeout: std::time::Duration,
) -> Result<Device> {
    connect_usb_with_timeout(serial, timeout).await
}

/// Provision and start the raw server manager on `dev` (lower-level than
/// [`connect`]; most users want [`connect`]/[`Device`]).
pub async fn connect_server(dev: AdbDevice, port: u16) -> Result<Server> {
    Server::connect(dev, port).await
}

/// Provision and start the raw server manager on `dev` within `timeout`.
pub async fn connect_server_with_timeout(
    dev: AdbDevice,
    port: u16,
    timeout: std::time::Duration,
) -> Result<Server> {
    Server::connect_with_timeout(dev, port, timeout).await
}
