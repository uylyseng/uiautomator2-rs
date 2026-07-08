//! Device / app metadata. Port of `uiautomator2/ext/info` (core subset; the
//! large phone-model lookup table from `conf.py` is deferred).

use crate::device::Device;
use crate::errors::Result;

/// Basic device identity (`device_info`).
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub serial: String,
    pub brand: String,
    pub model: String,
    pub sdk: String,
    pub version: String,
    pub arch: String,
}

impl Device {
    /// Collect device identity via `getprop` (`Info.device_info`).
    pub async fn device_info(&self) -> Result<DeviceInfo> {
        let adb = self.adb();
        Ok(DeviceInfo {
            serial: adb.getprop("ro.serialno").await.unwrap_or_default(),
            brand: adb.getprop("ro.product.brand").await.unwrap_or_default(),
            model: adb.getprop("ro.product.model").await.unwrap_or_default(),
            sdk: adb
                .getprop("ro.build.version.sdk")
                .await
                .unwrap_or_default(),
            version: adb
                .getprop("ro.build.version.release")
                .await
                .unwrap_or_default(),
            arch: adb.getprop("ro.product.cpu.abi").await.unwrap_or_default(),
        })
    }

    /// App version info (`app_info`) via adb.
    pub async fn app_info(&self, package_name: &str) -> Result<Option<adbutils::AppInfo>> {
        Ok(self.adb().app_info(package_name).await?)
    }
}
