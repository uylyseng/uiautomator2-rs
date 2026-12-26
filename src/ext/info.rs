//! Device / app metadata. Port of `uiautomator2/ext/info`, including a compact
//! marketing-name lookup table for common Android models.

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
    pub market_name: Option<String>,
}

/// Known model-code → marketing-name mappings (normalized uppercase, `-`/`_` removed).
const MODEL_TABLE: &[(&str, &str)] = &[
    // Google Pixel
    ("PIXEL6", "Pixel 6"),
    ("PIXEL6PRO", "Pixel 6 Pro"),
    ("PIXEL7", "Pixel 7"),
    ("PIXEL7PRO", "Pixel 7 Pro"),
    ("PIXEL8", "Pixel 8"),
    ("PIXEL8PRO", "Pixel 8 Pro"),
    ("PIXEL9", "Pixel 9"),
    ("PIXEL9PRO", "Pixel 9 Pro"),
    // Samsung Galaxy
    ("SMG9910", "Galaxy S21 5G"),
    ("SMG991B", "Galaxy S21 5G"),
    ("SMG9960", "Galaxy S21+ 5G"),
    ("SMG9980", "Galaxy S21 Ultra 5G"),
    ("SMG998B", "Galaxy S21 Ultra 5G"),
    ("SMS901B", "Galaxy S22"),
    ("SMS908B", "Galaxy S22 Ultra"),
    ("SMS911B", "Galaxy S23"),
    ("SMS918B", "Galaxy S23 Ultra"),
    ("SMS921B", "Galaxy S24"),
    ("SMS928B", "Galaxy S24 Ultra"),
    // Xiaomi / Redmi
    ("M2012K11AC", "Redmi K40"),
    ("M2102K1C", "Mi 11 Ultra"),
    ("2201122C", "Xiaomi 12 Pro"),
    ("2211133C", "Xiaomi 13"),
    ("23127PN0CC", "Xiaomi 14"),
    // OnePlus
    ("LE2120", "OnePlus 9 Pro"),
    ("NE2210", "OnePlus 10 Pro"),
    ("PHB110", "OnePlus 11"),
    ("PJD110", "OnePlus 12"),
];

/// Look up a human-readable marketing name for a `ro.product.model` code.
pub fn lookup_market_name(model: &str) -> Option<&'static str> {
    let key: String = model
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    MODEL_TABLE
        .iter()
        .find(|(code, _)| *code == key)
        .map(|(_, name)| *name)
}

impl DeviceInfo {
    /// Human-readable name (`market_name` if known, otherwise `model`).
    pub fn display_name(&self) -> &str {
        self.market_name.as_deref().unwrap_or(&self.model)
    }
}

impl Device {
    /// Collect device identity via `getprop` (`Info.device_info`).
    pub async fn device_info(&self) -> Result<DeviceInfo> {
        let adb = self.adb();
        let model = adb.getprop("ro.product.model").await?;
        let prop_market = adb
            .getprop("ro.product.marketname")
            .await
            .ok()
            .filter(|s| !s.is_empty());
        let market_name = prop_market.or_else(|| lookup_market_name(&model).map(str::to_owned));
        Ok(DeviceInfo {
            serial: adb.getprop("ro.serialno").await?,
            brand: adb.getprop("ro.product.brand").await?,
            model,
            sdk: adb.getprop("ro.build.version.sdk").await?,
            version: adb.getprop("ro.build.version.release").await?,
            arch: adb.getprop("ro.product.cpu.abi").await?,
            market_name,
        })
    }

    /// App version info (`app_info`) via adb.
    pub async fn app_info(&self, package_name: &str) -> Result<Option<adbutils::AppInfo>> {
        Ok(self.adb().app_info(package_name).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_normalized_model_codes() {
        assert_eq!(lookup_market_name("SM-G9980"), Some("Galaxy S21 Ultra 5G"));
        assert_eq!(lookup_market_name("SM_G9980"), Some("Galaxy S21 Ultra 5G"));
        assert_eq!(lookup_market_name("Pixel 8 Pro"), Some("Pixel 8 Pro"));
        assert_eq!(lookup_market_name("UNKNOWN_MODEL_XYZ"), None);
    }
}
