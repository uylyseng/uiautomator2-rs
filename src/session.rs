//! App session. Port of `Session` in `uiautomator2/__init__.py:910`.
//!
//! A session ties operations to a specific app launch: if the app's pid changes
//! (crash/restart), JSON-RPC calls raise [`Error::SessionBroken`].

use crate::device::Device;
use crate::errors::{Error, Result};

/// An app-scoped handle over a [`Device`].
#[derive(Clone)]
pub struct Session {
    device: Device,
    package_name: String,
    pid: Option<i64>,
}

impl Session {
    /// Start (or attach to) `package_name` and open a session.
    pub async fn open(device: Device, package_name: &str, attach: bool) -> Result<Self> {
        if !attach {
            device.app_start(package_name, None).await?;
        }
        let pid = match pidof(&device, package_name).await {
            Some(pid) => pid,
            None if !attach => {
                let pid = device.app_wait(package_name, 20.0, false).await?;
                if pid == 0 {
                    return Err(Error::AppNotFound(package_name.to_string()));
                }
                pid
            }
            None => return Err(Error::AppNotFound(package_name.to_string())),
        };
        Ok(Self {
            device: device.clone(),
            package_name: package_name.to_string(),
            pid: Some(pid),
        })
    }

    /// The underlying device (all `Device` methods are available through it).
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The session's package name.
    pub fn package_name(&self) -> &str {
        &self.package_name
    }

    /// Current app pid, if running (`pid`).
    pub async fn pid(&self) -> Option<i64> {
        pidof(&self.device, &self.package_name).await
    }

    /// Whether the app is still running (`running`).
    pub async fn running(&self) -> bool {
        self.pid().await.is_some()
    }

    /// Verify the session is still valid (pid unchanged); errors otherwise.
    /// Mirrors `Session.jsonrpc_call`'s pid guard.
    pub async fn check_alive(&self) -> Result<()> {
        let current = self.pid().await;
        match (self.pid, current) {
            (Some(expected), Some(actual)) if expected == actual => Ok(()),
            _ => Err(Error::SessionBroken(format!(
                "{} pid changed {:?} -> {:?}",
                self.package_name, self.pid, current
            ))),
        }
    }

    /// Restart the app and refresh the session pid (`restart`).
    pub async fn restart(&mut self) -> Result<()> {
        self.device.app_stop(&self.package_name).await?;
        self.device.app_start(&self.package_name, None).await?;
        let pid = self
            .device
            .app_wait(&self.package_name, 20.0, false)
            .await?;
        if pid == 0 {
            return Err(Error::AppNotFound(self.package_name.clone()));
        }
        self.pid = Some(pid);
        Ok(())
    }

    /// Stop the app (`close`).
    pub async fn close(&self) -> Result<()> {
        self.device.app_stop(&self.package_name).await
    }
}

/// Resolve an app's pid via `pidof`.
async fn pidof(device: &Device, package_name: &str) -> Option<i64> {
    let out = device.adb().shell(["pidof", package_name]).await.ok()?;
    out.split_whitespace().next()?.parse().ok()
}
