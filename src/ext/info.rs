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
            serial: adb.getprop("ro.serialno").await?,
            brand: adb.getprop("ro.product.brand").await?,
            model: adb.getprop("ro.product.model").await?,
            sdk: adb.getprop("ro.build.version.sdk").await?,
            version: adb.getprop("ro.build.version.release").await?,
            arch: adb.getprop("ro.product.cpu.abi").await?,
        })
    }

    /// App version info (`app_info`) via adb.
    pub async fn app_info(&self, package_name: &str) -> Result<Option<adbutils::AppInfo>> {
        Ok(self.adb().app_info(package_name).await?)
    }
}
