//! Async Rust client for [uiautomator2](https://github.com/openatx/uiautomator2)
//! Android UI automation. Built on the `adbutils` crate.
//!
//! The high-level `Device` API (`d(text="OK").click()`) lands in M2; M1 provides
//! the transport ([`jsonrpc`]) and on-device server lifecycle ([`server::Server`]).

pub mod device;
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

pub use device::{connect_usb, Device};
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

/// Provision and start the raw server manager on `dev` (lower-level than
/// [`connect`]; most users want [`connect`]/[`Device`]).
pub async fn connect_server(dev: AdbDevice, port: u16) -> Result<Server> {
    Server::connect(dev, port).await
}
