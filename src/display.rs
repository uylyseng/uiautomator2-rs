//! Virtual display and display IME policy APIs.
//! Port of the `openatx/uiautomator2` `3.13.0–3.16.0` display management APIs
//! targeting `u2.apk` `0.5.11`.

use serde_json::{json, Value};

use crate::device::Device;
use crate::errors::{Error, Result};

// ---- Display.getFlags() focus-isolation bits (Android 14+) ------------------

/// `Display.FLAG_TRUSTED` (hidden platform constant).
pub const DISPLAY_FLAG_TRUSTED: i64 = 1 << 7;
/// `Display.FLAG_OWN_FOCUS` (hidden platform constant).
pub const DISPLAY_FLAG_OWN_FOCUS: i64 = 1 << 11;
/// `Display.FLAG_STEAL_TOP_FOCUS_DISABLED` (hidden platform constant).
pub const DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED: i64 = 1 << 12;

// ---- DisplayManager.VIRTUAL_DISPLAY_FLAG_* bits -----------------------------

pub const VIRTUAL_DISPLAY_FLAG_PUBLIC: u32 = 1 << 0;
pub const VIRTUAL_DISPLAY_FLAG_PRESENTATION: u32 = 1 << 1;
pub const VIRTUAL_DISPLAY_FLAG_SECURE: u32 = 1 << 2;
pub const VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY: u32 = 1 << 3;
pub const VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR: u32 = 1 << 4;
pub const VIRTUAL_DISPLAY_FLAG_CAN_SHOW_WITH_INSECURE_KEYGUARD: u32 = 1 << 5;
pub const VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH: u32 = 1 << 6;
pub const VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT: u32 = 1 << 7;
pub const VIRTUAL_DISPLAY_FLAG_DESTROY_CONTENT_ON_REMOVAL: u32 = 1 << 8;
pub const VIRTUAL_DISPLAY_FLAG_SHOULD_SHOW_SYSTEM_DECORATIONS: u32 = 1 << 9;
pub const VIRTUAL_DISPLAY_FLAG_TRUSTED: u32 = 1 << 10;
pub const VIRTUAL_DISPLAY_FLAG_OWN_DISPLAY_GROUP: u32 = 1 << 11;
pub const VIRTUAL_DISPLAY_FLAG_ALWAYS_UNLOCKED: u32 = 1 << 12;
pub const VIRTUAL_DISPLAY_FLAG_TOUCH_FEEDBACK_DISABLED: u32 = 1 << 13;
pub const VIRTUAL_DISPLAY_FLAG_OWN_FOCUS: u32 = 1 << 14;
pub const VIRTUAL_DISPLAY_FLAG_DEVICE_DISPLAY_GROUP: u32 = 1 << 15;
pub const VIRTUAL_DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED: u32 = 1 << 16;
pub const VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH: u32 = 1 << 17;

/// Default flags used when [`VirtualDisplayOptions::flags`] is `None`:
/// a public, touchable, focus-isolated display (Android 14+ focus flags are
/// ignored on older systems).
pub const DEFAULT_VIRTUAL_DISPLAY_FLAGS: u32 = VIRTUAL_DISPLAY_FLAG_PUBLIC
    | VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
    | VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH
    | VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT
    | VIRTUAL_DISPLAY_FLAG_TRUSTED
    | VIRTUAL_DISPLAY_FLAG_OWN_DISPLAY_GROUP
    | VIRTUAL_DISPLAY_FLAG_ALWAYS_UNLOCKED
    | VIRTUAL_DISPLAY_FLAG_TOUCH_FEEDBACK_DISABLED
    | VIRTUAL_DISPLAY_FLAG_OWN_FOCUS
    | VIRTUAL_DISPLAY_FLAG_DEVICE_DISPLAY_GROUP
    | VIRTUAL_DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED;

/// WindowManager `DISPLAY_IME_POLICY_*` values controlling where the software
/// keyboard may appear for a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayImePolicy {
    /// Show the IME locally on the display (`DISPLAY_IME_POLICY_LOCAL = 0`).
    Local,
    /// Show the IME on the fallback/primary display (`DISPLAY_IME_POLICY_FALLBACK_DISPLAY = 1`).
    FallbackDisplay,
    /// Refuse the IME on the display (`DISPLAY_IME_POLICY_HIDE = 2`).
    Hide,
}

impl DisplayImePolicy {
    /// Wire integer value expected by `u2.apk`.
    pub fn as_i64(self) -> i64 {
        match self {
            DisplayImePolicy::Local => 0,
            DisplayImePolicy::FallbackDisplay => 1,
            DisplayImePolicy::Hide => 2,
        }
    }

    /// Parse a wire integer value returned by `getDisplayImePolicy`.
    pub fn from_i64(v: i64) -> Option<Self> {
        match v {
            0 => Some(DisplayImePolicy::Local),
            1 => Some(DisplayImePolicy::FallbackDisplay),
            2 => Some(DisplayImePolicy::Hide),
            _ => None,
        }
    }
}

/// Basic display geometry returned by `getDisplays` (`Device::displays`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    pub id: i64,
    pub width: u32,
    pub height: u32,
}

fn parse_displays(v: &Value) -> Vec<DisplayInfo> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(DisplayInfo {
                id: item.get("id")?.as_i64()?,
                width: item.get("width")?.as_u64()? as u32,
                height: item.get("height")?.as_u64()? as u32,
            })
        })
        .collect()
}

/// Configuration for [`Device::create_virtual_display`].
#[derive(Debug, Clone)]
pub struct VirtualDisplayOptions {
    /// Display name shown by `dumpsys display` (default `"u2"`).
    pub name: String,
    /// Width in pixels; `None` uses the main display width.
    pub width: Option<u32>,
    /// Height in pixels; `None` uses the main display height.
    pub height: Option<u32>,
    /// Density in dpi; `0` auto-scales from the main display.
    pub dpi: u32,
    /// Raw `VIRTUAL_DISPLAY_FLAG_*` bitmask; `None` uses [`DEFAULT_VIRTUAL_DISPLAY_FLAGS`].
    pub flags: Option<u32>,
    /// Destroy apps on the display when released instead of moving them to display 0.
    pub destroy_content: bool,
    /// Allow system decorations (system bars / IME); requires `VIRTUAL_DISPLAY_FLAG_TRUSTED`.
    pub system_decorations: bool,
    /// IME policy applied after creation; `None` leaves the platform default (`-1`).
    pub ime_policy: Option<DisplayImePolicy>,
}

impl Default for VirtualDisplayOptions {
    fn default() -> Self {
        Self {
            name: "u2".to_string(),
            width: None,
            height: None,
            dpi: 0,
            flags: None,
            destroy_content: true,
            system_decorations: false,
            ime_policy: Some(DisplayImePolicy::Local),
        }
    }
}

impl VirtualDisplayOptions {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }

    pub fn dpi(mut self, dpi: u32) -> Self {
        self.dpi = dpi;
        self
    }

    pub fn flags(mut self, flags: u32) -> Self {
        self.flags = Some(flags);
        self
    }

    pub fn destroy_content(mut self, destroy: bool) -> Self {
        self.destroy_content = destroy;
        self
    }

    pub fn system_decorations(mut self, enabled: bool) -> Self {
        self.system_decorations = enabled;
        self
    }

    pub fn ime_policy(mut self, policy: Option<DisplayImePolicy>) -> Self {
        self.ime_policy = policy;
        self
    }
}

/// Build the JSON-RPC params array for `createVirtualDisplay`.
fn create_virtual_display_params(
    opts: &VirtualDisplayOptions,
    width: u32,
    height: u32,
) -> Result<Value> {
    if opts.name.trim().is_empty() {
        return Err(Error::RpcInvalid(
            "virtual display name must be non-empty".into(),
        ));
    }
    if width == 0 || height == 0 {
        return Err(Error::RpcInvalid(format!(
            "virtual display dimensions must be > 0, got {width}x{height}"
        )));
    }
    let flags = opts.flags.unwrap_or(DEFAULT_VIRTUAL_DISPLAY_FLAGS);
    let policy = opts.ime_policy.map_or(-1, DisplayImePolicy::as_i64);
    Ok(json!([
        opts.name,
        width,
        height,
        opts.dpi,
        flags,
        opts.destroy_content,
        opts.system_decorations,
        policy
    ]))
}

fn validate_display_id(display_id: i64) -> Result<()> {
    if display_id < 0 {
        return Err(Error::RpcInvalid(format!(
            "display_id must be >= 0, got {display_id}"
        )));
    }
    Ok(())
}

/// True if `flags` from `Display.getFlags()` contains all Android 14+ focus-isolation bits.
pub fn has_focus_isolation_flags(flags: i64) -> bool {
    flags >= 0
        && (flags & DISPLAY_FLAG_TRUSTED) != 0
        && (flags & DISPLAY_FLAG_OWN_FOCUS) != 0
        && (flags & DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED) != 0
}

impl Device {
    /// List active displays (`getDisplays`).
    pub async fn displays(&self) -> Result<Vec<DisplayInfo>> {
        let v = self.jsonrpc("getDisplays", json!([])).await?;
        Ok(parse_displays(&v))
    }

    /// Bounds `(left, top, right, bottom)` of the IME window on this handle's
    /// display (`getImeWindow`), or `None` if no IME window is shown there.
    pub async fn ime_window(&self) -> Result<Option<(i64, i64, i64, i64)>> {
        let v = self
            .jsonrpc("getImeWindow", json!([self.display_id()]))
            .await?;
        let Some(arr) = v.as_array() else {
            return Ok(None);
        };
        if arr.len() < 4 {
            return Ok(None);
        }
        let (Some(l), Some(t), Some(r), Some(b)) = (
            arr[0].as_i64(),
            arr[1].as_i64(),
            arr[2].as_i64(),
            arr[3].as_i64(),
        ) else {
            return Ok(None);
        };
        Ok(Some((l, t, r, b)))
    }

    /// Read the raw `Display.getFlags()` bitmask of a display (`getDisplayFlags`).
    /// Returns `-1` when the display is unknown or the platform does not expose flags.
    pub async fn get_display_flags(&self, display_id: i64) -> Result<i64> {
        validate_display_id(display_id)?;
        let v = self.jsonrpc("getDisplayFlags", json!([display_id])).await?;
        Ok(v.as_i64().unwrap_or(-1))
    }

    /// Whether `display_id` reports `TRUSTED | OWN_FOCUS | STEAL_TOP_FOCUS_DISABLED`.
    pub async fn is_display_focus_isolated(&self, display_id: i64) -> Result<bool> {
        Ok(has_focus_isolation_flags(
            self.get_display_flags(display_id).await?,
        ))
    }

    /// Set the IME policy of a display (`setDisplayImePolicy`).
    /// Returns `true` only when the platform confirms the requested policy.
    pub async fn set_display_ime_policy(
        &self,
        display_id: i64,
        policy: DisplayImePolicy,
    ) -> Result<bool> {
        validate_display_id(display_id)?;
        let v = self
            .jsonrpc("setDisplayImePolicy", json!([display_id, policy.as_i64()]))
            .await?;
        Ok(v.as_bool().unwrap_or(false))
    }

    /// Read the IME policy of a display (`getDisplayImePolicy`).
    /// Returns `None` when the platform reports no readable policy (e.g. `-1`).
    pub async fn get_display_ime_policy(
        &self,
        display_id: i64,
    ) -> Result<Option<DisplayImePolicy>> {
        validate_display_id(display_id)?;
        let v = self
            .jsonrpc("getDisplayImePolicy", json!([display_id]))
            .await?;
        Ok(v.as_i64().and_then(DisplayImePolicy::from_i64))
    }

    /// Create a virtual display and return its display id (`createVirtualDisplay`).
    pub async fn create_virtual_display(&self, opts: VirtualDisplayOptions) -> Result<i64> {
        let (width, height) = match (opts.width, opts.height) {
            (Some(w), Some(h)) => (w, h),
            (w_opt, h_opt) => {
                let (mw, mh) = self.window_size().await?;
                (w_opt.unwrap_or(mw), h_opt.unwrap_or(mh))
            }
        };
        let params = create_virtual_display_params(&opts, width, height)?;
        let v = self.jsonrpc("createVirtualDisplay", params).await?;
        let display_id = v.as_i64().unwrap_or(-1);
        if display_id < 0 {
            return Err(Error::RpcUnknown {
                message: format!(
                    "createVirtualDisplay failed for {:?} ({width}x{height}@{}, flags=0x{:x})",
                    opts.name,
                    opts.dpi,
                    opts.flags.unwrap_or(DEFAULT_VIRTUAL_DISPLAY_FLAGS)
                ),
                data: None,
            });
        }
        Ok(display_id)
    }

    /// Resize a virtual display (`resizeVirtualDisplay`).
    pub async fn resize_virtual_display(
        &self,
        display_id: i64,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<bool> {
        validate_display_id(display_id)?;
        if width == 0 || height == 0 {
            return Err(Error::RpcInvalid(format!(
                "virtual display dimensions must be > 0, got {width}x{height}"
            )));
        }
        let v = self
            .jsonrpc(
                "resizeVirtualDisplay",
                json!([display_id, width, height, dpi]),
            )
            .await?;
        Ok(v.as_bool().unwrap_or(false))
    }

    /// Set a virtual display's rotation (`setVirtualDisplayRotation`).
    /// `rotation` must be a `Surface.ROTATION_*` value in `0..=3`.
    pub async fn set_virtual_display_rotation(
        &self,
        display_id: i64,
        rotation: i64,
    ) -> Result<bool> {
        validate_display_id(display_id)?;
        if !(0..=3).contains(&rotation) {
            return Err(Error::RpcInvalid(format!(
                "rotation must be 0, 1, 2, or 3, got {rotation}"
            )));
        }
        let v = self
            .jsonrpc("setVirtualDisplayRotation", json!([display_id, rotation]))
            .await?;
        Ok(v.as_bool().unwrap_or(false))
    }

    /// Release a virtual display (`releaseVirtualDisplay`).
    pub async fn release_virtual_display(&self, display_id: i64) -> Result<bool> {
        validate_display_id(display_id)?;
        let v = self
            .jsonrpc("releaseVirtualDisplay", json!([display_id]))
            .await?;
        let released = v.as_bool().unwrap_or(false);
        if released {
            self.clear_touch_state(display_id);
        }
        Ok(released)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_policy_round_trips() {
        for (p, n) in [
            (DisplayImePolicy::Local, 0),
            (DisplayImePolicy::FallbackDisplay, 1),
            (DisplayImePolicy::Hide, 2),
        ] {
            assert_eq!(p.as_i64(), n);
            assert_eq!(DisplayImePolicy::from_i64(n), Some(p));
        }
        assert_eq!(DisplayImePolicy::from_i64(-1), None);
        assert_eq!(DisplayImePolicy::from_i64(9), None);
    }

    #[test]
    fn create_params_match_upstream_order() {
        let opts = VirtualDisplayOptions::default();
        let p = create_virtual_display_params(&opts, 1080, 1920).unwrap();
        assert_eq!(
            p,
            json!([
                "u2",
                1080,
                1920,
                0,
                DEFAULT_VIRTUAL_DISPLAY_FLAGS,
                true,
                false,
                0
            ])
        );

        let custom = VirtualDisplayOptions::new("vd")
            .size(720, 1280)
            .dpi(320)
            .flags(VIRTUAL_DISPLAY_FLAG_PUBLIC | VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH)
            .destroy_content(false)
            .system_decorations(true)
            .ime_policy(None);
        let p = create_virtual_display_params(&custom, 720, 1280).unwrap();
        assert_eq!(p, json!(["vd", 720, 1280, 320, 0x41, false, true, -1]));
    }

    #[test]
    fn create_params_rejects_blank_name_or_zero_size() {
        assert!(
            create_virtual_display_params(&VirtualDisplayOptions::new("  "), 100, 100).is_err()
        );
        assert!(create_virtual_display_params(&VirtualDisplayOptions::default(), 0, 100).is_err());
        assert!(create_virtual_display_params(&VirtualDisplayOptions::default(), 100, 0).is_err());
    }

    #[test]
    fn focus_isolation_flag_check() {
        let isolated =
            DISPLAY_FLAG_TRUSTED | DISPLAY_FLAG_OWN_FOCUS | DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED;
        assert!(has_focus_isolation_flags(isolated));
        assert!(!has_focus_isolation_flags(
            DISPLAY_FLAG_TRUSTED | DISPLAY_FLAG_OWN_FOCUS
        ));
        assert!(!has_focus_isolation_flags(-1));
    }

    #[test]
    fn default_flags_match_upstream_bitmask() {
        assert_eq!(
            DEFAULT_VIRTUAL_DISPLAY_FLAGS,
            (1 << 0)
                | (1 << 3)
                | (1 << 6)
                | (1 << 7)
                | (1 << 10)
                | (1 << 11)
                | (1 << 12)
                | (1 << 13)
                | (1 << 14)
                | (1 << 15)
                | (1 << 16)
        );
    }

    #[test]
    fn parse_displays_extracts_valid_entries() {
        let v = json!([
            {"id": 0, "width": 1080, "height": 2400},
            {"id": 5, "width": 720, "height": 1280},
            {"id": 9}
        ]);
        assert_eq!(
            parse_displays(&v),
            vec![
                DisplayInfo {
                    id: 0,
                    width: 1080,
                    height: 2400
                },
                DisplayInfo {
                    id: 5,
                    width: 720,
                    height: 1280
                },
            ]
        );
    }
}
