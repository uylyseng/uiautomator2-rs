//! The high-level `Device`. Port of `uiautomator2/__init__.py` (`_Device` +
//! `_AppMixIn`), delegating to three backends: JSON-RPC (on-device server),
//! `adb_device` (the `adbutils` handle), and `shell`.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use adbutils::{AdbDevice, RunningAppInfo};
use image::RgbImage;
use regex::Regex;
use serde_json::{json, Value};

use crate::errors::{Error, Result};
use crate::proto::{DEFAULT_SERVER_PORT, HTTP_TIMEOUT, SCROLL_STEPS, STEPS_PER_SEC};
use crate::selector::Selector;
use crate::server::Server;
use crate::settings::Settings;
use crate::uiobject::UiObject;

/// Our own on-device helper packages, never touched by bulk app operations.
const OUR_APPS: [&str; 3] = [
    "com.github.uiautomator",
    "com.github.uiautomator.test",
    crate::server::HELPER_PACKAGE,
];

/// A connected device (optionally scoped to a specific display id) with the
/// uiautomator2 server running.
#[derive(Clone)]
pub struct Device {
    server: Arc<Server>,
    settings: Arc<Mutex<Settings>>,
    display_id: i64,
    #[cfg(feature = "xpath")]
    watcher: Arc<crate::watcher::WatcherState>,
}

impl Device {
    /// Wrap a started server.
    pub(crate) fn new(server: Server) -> Self {
        Self {
            server: Arc::new(server),
            settings: Arc::new(Mutex::new(Settings::default())),
            display_id: 0,
            #[cfg(feature = "xpath")]
            watcher: Arc::new(crate::watcher::WatcherState::default()),
        }
    }

    /// Return a handle sharing this connection and settings, scoped to `display_id`.
    /// Mirrors `d.display(display_id)`.
    pub fn display(&self, display_id: i64) -> Result<Self> {
        if display_id < 0 {
            return Err(Error::RpcInvalid(format!(
                "display_id must be >= 0, got {display_id}"
            )));
        }
        Ok(Self {
            server: self.server.clone(),
            settings: self.settings.clone(),
            display_id,
            #[cfg(feature = "xpath")]
            watcher: self.watcher.clone(),
        })
    }

    #[cfg(feature = "xpath")]
    pub(crate) fn shared_watcher(&self) -> Arc<crate::watcher::WatcherState> {
        self.watcher.clone()
    }

    /// The display id this handle targets (`0` for the primary display).
    pub fn display_id(&self) -> i64 {
        self.display_id
    }

    /// The default wait timeout (`settings.wait_timeout`).
    pub fn wait_timeout(&self) -> f64 {
        self.settings.lock().unwrap().wait_timeout
    }

    /// Set the default wait timeout.
    pub fn set_wait_timeout(&self, seconds: f64) {
        self.settings.lock().unwrap().wait_timeout = seconds;
    }

    /// A snapshot of the current settings.
    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Replace the settings.
    pub fn set_settings(&self, s: Settings) {
        *self.settings.lock().unwrap() = s;
    }

    /// Connect to a device and start the server (`connect_usb`).
    pub async fn connect(dev: AdbDevice, port: u16) -> Result<Self> {
        Ok(Self::new(Server::connect(dev, port).await?))
    }

    /// Connect to a device and start the server within `timeout`.
    pub async fn connect_with_timeout(
        dev: AdbDevice,
        port: u16,
        timeout: Duration,
    ) -> Result<Self> {
        Ok(Self::new(
            Server::connect_with_timeout(dev, port, timeout).await?,
        ))
    }

    /// The underlying adb device handle (`adb_device`).
    pub fn adb(&self) -> &AdbDevice {
        self.server.device()
    }

    /// The server manager.
    pub fn server(&self) -> &Server {
        &self.server
    }

    // ---- JSON-RPC ------------------------------------------------------------

    /// Raw JSON-RPC call with the default HTTP timeout.
    pub async fn jsonrpc(&self, method: &str, params: Value) -> Result<Value> {
        self.jsonrpc_timeout(method, params, Duration::from_secs_f64(HTTP_TIMEOUT))
            .await
    }

    /// Raw JSON-RPC call with an explicit timeout.
    pub async fn jsonrpc_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.server.jsonrpc_call(method, params, timeout).await
    }

    // ---- info ----------------------------------------------------------------

    /// Device info (`deviceInfo`): display size, rotation, screenOn, etc.
    pub async fn info(&self) -> Result<Value> {
        self.jsonrpc("deviceInfo", json!([])).await
    }

    /// Screen size in pixels (`window_size`). Uses `deviceInfo` JSON-RPC on display 0
    /// (faster than `adb wm size` and reflects current rotation), falling back to adb;
    /// uses `getDisplays()` when scoped to a secondary display.
    pub async fn window_size(&self) -> Result<(u32, u32)> {
        if self.display_id == 0 {
            if let Ok(info) = self.info().await {
                let w = info.get("displayWidth").and_then(Value::as_u64).unwrap_or(0);
                let h = info
                    .get("displayHeight")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if w > 0 && h > 0 {
                    return Ok((w as u32, h as u32));
                }
            }
            let ws = self.adb().window_size(None).await?;
            return Ok((ws.width, ws.height));
        }
        let displays = self.displays().await?;
        displays
            .into_iter()
            .find(|d| d.id == self.display_id)
            .map(|d| (d.width, d.height))
            .ok_or_else(|| Error::RpcUnknown {
                message: format!("display {} not found", self.display_id),
                data: None,
            })
    }

    /// Convert possibly-fractional coords to absolute pixels (`pos_rel2abs`):
    /// any value `< 1.0` is treated as a fraction of the screen.
    pub(crate) async fn abs_pos(&self, x: f64, y: f64) -> Result<(i64, i64)> {
        let (mut ax, mut ay) = (x, y);
        if x < 1.0 || y < 1.0 {
            let (w, h) = self.window_size().await?;
            if x < 1.0 {
                ax = w as f64 * x;
            }
            if y < 1.0 {
                ay = h as f64 * y;
            }
        }
        Ok((ax as i64, ay as i64))
    }

    // ---- input ---------------------------------------------------------------

    /// Tap at (x, y) (`click`). Coords `< 1.0` are screen fractions.
    pub async fn click(&self, x: f64, y: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc("click", click_params(ax, ay, None, self.display_id))
            .await?;
        Ok(())
    }

    /// Double tap (`double_click`).
    pub async fn double_click(&self, x: f64, y: f64, duration: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc("touchDown", inject_touch_params(0, ax, ay, self.display_id))
            .await?;
        tokio::time::sleep(Duration::from_secs_f64(duration)).await;
        self.jsonrpc("touchUp", inject_touch_params(1, ax, ay, self.display_id))
            .await?;
        self.jsonrpc("click", click_params(ax, ay, None, self.display_id))
            .await?;
        Ok(())
    }

    /// Long press at (x, y) for `duration` seconds (`long_click`).
    pub async fn long_click(&self, x: f64, y: f64, duration: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        let ms = (duration * 1000.0) as i64;
        self.jsonrpc("click", click_params(ax, ay, Some(ms), self.display_id))
            .await?;
        Ok(())
    }

    /// Long press at (x, y) implemented as a zero-length swipe (`long_click(use_swipe=True)`).
    /// Applies the upstream `1.5×` long-press ratio and bounds `duration` to leave
    /// headroom before `HTTP_TIMEOUT` so RPC retry cannot duplicate the gesture.
    pub async fn long_click_swipe(&self, x: f64, y: f64, duration: f64) -> Result<()> {
        const STEP_SECS: f64 = 0.005;
        const PRESS_RATIO: f64 = 1.5;
        const MARGIN_SECS: f64 = 10.0;
        let max_duration = (HTTP_TIMEOUT - MARGIN_SECS) / PRESS_RATIO;
        if !(0.0..=max_duration).contains(&duration) {
            return Err(Error::RpcInvalid(format!(
                "long_click_swipe duration {duration}s must be in 0.0..={max_duration:.1}s"
            )));
        }
        let (ax, ay) = self.abs_pos(x, y).await?;
        let steps = ((duration / STEP_SECS) * PRESS_RATIO).round().max(2.0) as i64;
        self.jsonrpc(
            "swipe",
            swipe_params(ax, ay, ax, ay, steps, self.display_id),
        )
        .await?;
        Ok(())
    }

    /// Convert two possibly-fractional points to absolute pixels with at most one `window_size` RPC.
    async fn abs_pair(&self, x1: f64, y1: f64, x2: f64, y2: f64) -> Result<((i64, i64), (i64, i64))> {
        if x1 < 1.0 || y1 < 1.0 || x2 < 1.0 || y2 < 1.0 {
            let (w, h) = self.window_size().await?;
            let (wf, hf) = (w as f64, h as f64);
            let scale = |x: f64, y: f64| {
                (
                    if x < 1.0 { (wf * x) as i64 } else { x as i64 },
                    if y < 1.0 { (hf * y) as i64 } else { y as i64 },
                )
            };
            Ok((scale(x1, y1), scale(x2, y2)))
        } else {
            Ok(((x1 as i64, y1 as i64), (x2 as i64, y2 as i64)))
        }
    }

    /// Swipe from (fx, fy) to (tx, ty) (`swipe`). `duration` → steps
    /// (`int(duration*200)`); defaults to `SCROLL_STEPS`.
    pub async fn swipe(
        &self,
        fx: f64,
        fy: f64,
        tx: f64,
        ty: f64,
        duration: Option<f64>,
    ) -> Result<()> {
        let ((afx, afy), (atx, aty)) = self.abs_pair(fx, fy, tx, ty).await?;
        let steps = duration
            .map(|d| (d * STEPS_PER_SEC) as i64)
            .unwrap_or(SCROLL_STEPS as i64);
        self.jsonrpc(
            "swipe",
            swipe_params(afx, afy, atx, aty, steps, self.display_id),
        )
        .await?;
        Ok(())
    }

    /// Drag from (sx, sy) to (ex, ey) (`drag`).
    pub async fn drag(&self, sx: f64, sy: f64, ex: f64, ey: f64, duration: f64) -> Result<()> {
        let ((asx, asy), (aex, aey)) = self.abs_pair(sx, sy, ex, ey).await?;
        let steps = (duration * STEPS_PER_SEC) as i64;
        self.jsonrpc(
            "drag",
            swipe_params(asx, asy, aex, aey, steps, self.display_id),
        )
        .await?;
        Ok(())
    }

    /// Swipe through a sequence of points (`swipe_points`).
    pub async fn swipe_points(&self, points: &[(i64, i64)], duration: f64) -> Result<()> {
        let flat: Vec<i64> = points.iter().flat_map(|&(x, y)| [x, y]).collect();
        let steps = (duration * STEPS_PER_SEC) as i64;
        let params = if self.display_id == 0 {
            json!([flat, steps])
        } else {
            json!([flat, steps, self.display_id])
        };
        self.jsonrpc("swipePoints", params).await?;
        Ok(())
    }

    /// Press a key code (`press`, int form → `pressKeyCode`).
    pub async fn press_code(&self, key_code: i64) -> Result<()> {
        let params = if self.display_id == 0 {
            json!([key_code])
        } else {
            json!([key_code, 0, self.display_id])
        };
        self.jsonrpc("pressKeyCode", params).await?;
        Ok(())
    }

    /// Press a named key (`press`, str form → `pressKey`, e.g. `"home"`, `"back"`).
    pub async fn press(&self, key: &str) -> Result<()> {
        let params = if self.display_id == 0 {
            json!([key])
        } else {
            json!([key, self.display_id])
        };
        self.jsonrpc("pressKey", params).await?;
        Ok(())
    }

    /// `input keyevent <v>` via adb shell on display 0, or targeted `pressKey`
    /// on secondary displays (matching `openatx/uiautomator2` `3.14+`).
    pub async fn keyevent(&self, v: &str) -> Result<()> {
        if self.display_id == 0 {
            self.adb().keyevent(v).await?;
        } else {
            let key = v.to_ascii_lowercase();
            self.jsonrpc("pressKey", json!([key, self.display_id]))
                .await?;
        }
        Ok(())
    }

    /// Type text using directed key events instead of switching the IME (`sendText`).
    /// Especially useful on secondary/virtual displays (Android 13+).
    pub async fn send_text(&self, text: &str) -> Result<bool> {
        let v = self
            .jsonrpc("sendText", json!([text, self.display_id]))
            .await?;
        Ok(v.as_bool().unwrap_or(false))
    }

    /// Inject a low-level touch DOWN at (x, y) (`touch.down`).
    pub async fn touch_down(&self, x: f64, y: f64) -> Result<()> {
        self.inject_touch(0, x, y).await
    }

    /// Inject a low-level touch MOVE to (x, y) (`touch.move`).
    pub async fn touch_move(&self, x: f64, y: f64) -> Result<()> {
        self.inject_touch(2, x, y).await
    }

    /// Inject a low-level touch UP at (x, y) (`touch.up`).
    pub async fn touch_up(&self, x: f64, y: f64) -> Result<()> {
        self.inject_touch(1, x, y).await
    }

    /// `injectInputEvent(action, x, y, 0[, display_id])` — DOWN=0, UP=1, MOVE=2.
    async fn inject_touch(&self, action: i64, x: f64, y: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc(
            "injectInputEvent",
            inject_touch_params(action, ax, ay, self.display_id),
        )
        .await?;
        Ok(())
    }

    /// Long-press a named key via `input keyevent --longpress` (`long_press`).
    pub async fn long_press(&self, key: &str) -> Result<()> {
        let up = key.to_uppercase();
        self.adb()
            .shell(["input", "keyevent", "--longpress", up.as_str()])
            .await?;
        Ok(())
    }

    /// Long-press a key code (`long_press`, int form).
    pub async fn long_press_code(&self, key_code: i64) -> Result<()> {
        let code = key_code.to_string();
        self.adb()
            .shell(["input", "keyevent", "--longpress", code.as_str()])
            .await?;
        Ok(())
    }

    // ---- screen --------------------------------------------------------------

    /// Screenshot (`takeScreenshot`, base64 JPEG on display 0 with adb fallback;
    /// `adb screencap -d <display_id>` on secondary displays).
    pub async fn screenshot(&self) -> Result<RgbImage> {
        self.screenshot_with_quality(Some(80)).await
    }

    /// Screenshot with optional JPEG quality (`1..=100`). Passing `None` on
    /// display 0 requests a lossless PNG from `GET /screenshot/0` (with adb
    /// fallback).
    pub async fn screenshot_with_quality(&self, quality: Option<u8>) -> Result<RgbImage> {
        if self.display_id != 0 {
            return Ok(self
                .adb()
                .screenshot(Some(self.display_id as i32), true)
                .await?);
        }
        if quality.is_none() {
            if let Ok(resp) = crate::jsonrpc::http_request(
                self.adb(),
                self.server.port(),
                "GET",
                "/screenshot/0",
                None,
                Duration::from_secs_f64(HTTP_TIMEOUT),
            )
            .await
            {
                if let Ok(img) = image::load_from_memory(&resp.body) {
                    return Ok(img.to_rgb8());
                }
            }
            return Ok(self.adb().screenshot(None, true).await?);
        }
        let q = quality.unwrap_or(80).clamp(1, 100);
        match self.jsonrpc("takeScreenshot", json!([1, q])).await {
            Ok(Value::String(b64)) => {
                use base64::Engine;
                // The server may wrap the base64 with newlines; strip whitespace.
                let cleaned: String = b64.split_whitespace().collect();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(cleaned.as_bytes())
                    .map_err(|e| Error::Http(format!("bad screenshot base64: {e}")))?;
                let img = image::load_from_memory(&bytes)
                    .map_err(|e| Error::Http(format!("bad screenshot jpeg: {e}")))?;
                Ok(img.to_rgb8())
            }
            Err(err) => {
                log::debug!("takeScreenshot RPC failed, falling back to adb screencap: {err}");
                Ok(self.adb().screenshot(None, true).await?)
            }
            _ => Ok(self.adb().screenshot(None, true).await?),
        }
    }

    /// Dump the window hierarchy XML (`dumpWindowHierarchy`), retried 3× on empty.
    pub async fn dump_hierarchy(&self, compressed: bool, max_depth: i64) -> Result<String> {
        self.dump_hierarchy_ext(compressed, max_depth, None).await
    }

    /// Dump the window hierarchy XML with optional `root_in_active` flag
    /// (matching `dump_hierarchy(..., root_in_active=...)`).
    pub async fn dump_hierarchy_ext(
        &self,
        compressed: bool,
        max_depth: i64,
        root_in_active: Option<bool>,
    ) -> Result<String> {
        let params = if self.display_id != 0 {
            json!([
                compressed,
                max_depth,
                root_in_active.unwrap_or(false),
                self.display_id
            ])
        } else if let Some(active) = root_in_active {
            json!([compressed, max_depth, active])
        } else {
            json!([compressed, max_depth])
        };
        for attempt in 0..3 {
            let v = self.jsonrpc("dumpWindowHierarchy", params.clone()).await?;
            if let Some(s) = v.as_str() {
                if !s.is_empty() {
                    return Ok(s.to_string());
                }
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(50 * (attempt + 1))).await;
            }
        }
        Err(Error::HierarchyEmpty(
            "dump_hierarchy returned empty".into(),
        ))
    }

    /// Wake the screen (`wakeUp`).
    pub async fn screen_on(&self) -> Result<()> {
        self.jsonrpc("wakeUp", json!([])).await?;
        Ok(())
    }

    /// Sleep the screen (`sleep`).
    pub async fn screen_off(&self) -> Result<()> {
        self.jsonrpc("sleep", json!([])).await?;
        Ok(())
    }

    /// Freeze/unfreeze rotation (`freezeRotation`).
    pub async fn freeze_rotation(&self, freezed: bool) -> Result<()> {
        self.jsonrpc("freezeRotation", json!([freezed])).await?;
        Ok(())
    }

    /// Set orientation: `"natural"`/`"left"`/`"right"`/`"upsidedown"`
    /// (`setOrientation`).
    pub async fn set_orientation(&self, orientation: &str) -> Result<()> {
        self.jsonrpc("setOrientation", json!([orientation])).await?;
        Ok(())
    }

    /// Current orientation (`orientation` getter), derived from
    /// `displayRotation`: `"natural"`/`"left"`/`"right"`/`"upsidedown"`.
    pub async fn orientation(&self) -> Result<String> {
        let info = self.info().await?;
        let rot = info
            .get("displayRotation")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Ok(match rot {
            1 => "left",
            2 => "upsidedown",
            3 => "right",
            _ => "natural",
        }
        .to_string())
    }

    // ---- toast / traversed text ---------------------------------------------

    /// The last toast message shown, if still cached (`last_toast`).
    pub async fn last_toast(&self) -> Result<Option<String>> {
        let v = self.jsonrpc("getLastToast", json!([])).await?;
        Ok(v.as_str().map(str::to_string))
    }

    /// Clear the cached last toast (`clear_toast`).
    pub async fn clear_toast(&self) -> Result<()> {
        self.jsonrpc("clearLastToast", json!([])).await?;
        Ok(())
    }

    /// Show a toast for `duration` seconds (`make_toast` / `toast.show`).
    ///
    /// Depends on server support: some `u2.jar` builds do not implement
    /// `makeToast` and return an RPC "method not found" error.
    pub async fn make_toast(&self, text: &str, duration: f64) -> Result<()> {
        self.jsonrpc("makeToast", json!([text, (duration * 1000.0) as i64]))
            .await?;
        Ok(())
    }

    /// Last accessibility-traversed text (`last_traversed_text`).
    pub async fn last_traversed_text(&self) -> Result<Option<String>> {
        let v = self.jsonrpc("getLastTraversedText", json!([])).await?;
        Ok(v.as_str().map(str::to_string))
    }

    /// Clear the last traversed text (`clear_traversed_text`).
    pub async fn clear_traversed_text(&self) -> Result<()> {
        self.jsonrpc("clearLastTraversedText", json!([])).await?;
        Ok(())
    }

    // ---- clipboard / misc (jsonrpc) -----------------------------------------

    /// Read the clipboard (`getClipboard`).
    pub async fn clipboard(&self) -> Result<String> {
        let v = self.jsonrpc("getClipboard", json!([])).await?;
        Ok(v.as_str().unwrap_or("").to_string())
    }

    /// Set the clipboard (`setClipboard`).
    pub async fn set_clipboard(&self, text: &str, label: Option<&str>) -> Result<()> {
        self.jsonrpc("setClipboard", json!([label.unwrap_or("label"), text]))
            .await?;
        Ok(())
    }

    /// Open the notification shade (`openNotification`).
    pub async fn open_notification(&self) -> Result<()> {
        self.jsonrpc("openNotification", json!([])).await?;
        Ok(())
    }

    /// Open quick settings (`openQuickSettings`).
    pub async fn open_quick_settings(&self) -> Result<()> {
        self.jsonrpc("openQuickSettings", json!([])).await?;
        Ok(())
    }

    /// Open a URL in the browser via adb (`open_url`).
    pub async fn open_url(&self, url: &str) -> Result<()> {
        self.adb().open_browser(url).await?;
        Ok(())
    }

    // ---- app management (delegates to adbutils) ------------------------------

    /// Foreground app info (`app_current`).
    ///
    /// On display 0: prefers `dumpsys activity activities`, falls back to
    /// `dumpsys window displays` (Android 15+ removed focus lines from
    /// `dumpsys window windows`), and finally to `adbutils::AdbDevice::app_current`.
    /// On secondary displays, delegates to [`Device::app_current_on_display`].
    pub async fn app_current(&self) -> Result<RunningAppInfo> {
        self.app_current_on_display(self.display_id).await
    }

    /// Foreground app info on a specific display id.
    /// Does not fall back to the primary display for non-zero `display_id`.
    pub async fn app_current_on_display(&self, display_id: i64) -> Result<RunningAppInfo> {
        if let Ok(out) = self
            .adb()
            .shell(["dumpsys", "activity", "activities"])
            .await
        {
            if let Some(info) = parse_foreground_app(&out, display_id) {
                return Ok(info);
            }
        }
        if let Ok(out) = self.adb().shell(["dumpsys", "window", "displays"]).await {
            if let Some(info) = parse_window_focus(&out, display_id) {
                return Ok(info);
            }
        }
        if display_id == 0 {
            return Ok(self.adb().app_current().await?);
        }
        Err(Error::AppNotFound(format!(
            "couldn't get focused app on display {display_id}"
        )))
    }

    /// Start an app (`app_start`). When scoped to a secondary display, launches
    /// via `am start --display <id>` because `monkey` cannot target a display.
    pub async fn app_start(&self, package_name: &str, activity: Option<&str>) -> Result<()> {
        if self.display_id == 0 {
            self.adb().app_start(package_name, activity).await?;
            return Ok(());
        }
        let disp = self.display_id.to_string();
        let mut args = vec![
            "am".to_string(),
            "start".to_string(),
            "-a".to_string(),
            "android.intent.action.MAIN".to_string(),
            "-c".to_string(),
            "android.intent.category.LAUNCHER".to_string(),
            "--display".to_string(),
            disp,
        ];
        if let Some(act) = activity {
            args.push("-n".to_string());
            args.push(format!("{package_name}/{act}"));
        } else {
            args.push(package_name.to_string());
        }
        self.adb().shell(args).await?;
        Ok(())
    }

    /// Stop an app (`app_stop`).
    pub async fn app_stop(&self, package_name: &str) -> Result<()> {
        self.adb().app_stop(package_name).await?;
        Ok(())
    }

    /// Clear app data (`app_clear`).
    pub async fn app_clear(&self, package_name: &str) -> Result<()> {
        self.adb().app_clear(package_name).await?;
        Ok(())
    }

    /// Install an APK from a path or URL (`app_install`).
    pub async fn app_install(&self, path_or_url: &str) -> Result<()> {
        self.adb()
            .install(path_or_url, true, false, &["-r", "-t"])
            .await?;
        Ok(())
    }

    /// List installed packages (`app_list`).
    pub async fn app_list(&self, filters: &[&str]) -> Result<Vec<String>> {
        Ok(self.adb().list_packages(filters).await?)
    }

    /// Package names of currently-running apps (`app_list_running`):
    /// installed packages intersected with process names from `ps`.
    pub async fn app_list_running(&self) -> Result<Vec<String>> {
        use std::collections::HashSet;
        let out = self.adb().shell(["pm", "list", "packages"]).await?;
        let packages: Vec<&str> = out
            .lines()
            .filter_map(|l| l.trim().strip_prefix("package:"))
            .collect();
        let ps = self.compat_shell_ps().await?;
        let procs: HashSet<&str> = ps
            .lines()
            .filter_map(|l| l.split_whitespace().last())
            .collect();
        Ok(packages
            .into_iter()
            .filter(|package| procs.contains(*package))
            .map(str::to_owned)
            .collect())
    }

    /// Wait until an app is launched, returning its pid (0 on timeout)
    /// (`app_wait`). `front=true` waits until it is the foreground app.
    pub async fn app_wait(&self, package_name: &str, timeout: f64, front: bool) -> Result<i64> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            let hit = if front {
                self.app_current()
                    .await
                    .map(|c| c.package == package_name)
                    .unwrap_or(false)
            } else {
                self.app_list_running()
                    .await?
                    .iter()
                    .any(|p| p == package_name)
            };
            if hit {
                if let Some(pid) = self.pidof_app(package_name).await? {
                    return Ok(pid);
                }
            }
            if Instant::now() >= deadline {
                return Ok(0);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Uninstall an app, returning whether it succeeded (`app_uninstall`).
    pub async fn app_uninstall(&self, package_name: &str) -> Result<bool> {
        let out = self.adb().shell(["pm", "uninstall", package_name]).await?;
        Ok(out.contains("Success"))
    }

    /// Uninstall all third-party apps except `excludes` (`app_uninstall_all`).
    /// Returns the packages that were targeted.
    pub async fn app_uninstall_all(&self, excludes: &[&str]) -> Result<Vec<String>> {
        let out = self.adb().shell(["pm", "list", "packages", "-3"]).await?;
        let pkgs: Vec<String> = out
            .lines()
            .filter_map(|l| l.trim().strip_prefix("package:"))
            .filter(|p| !OUR_APPS.contains(p) && !excludes.contains(p))
            .map(|p| p.to_string())
            .collect();
        for p in &pkgs {
            let _ = self.app_uninstall(p).await;
        }
        Ok(pkgs)
    }

    /// Stop all third-party apps except `excludes` (`app_stop_all`).
    /// Returns the packages that were stopped.
    pub async fn app_stop_all(&self, excludes: &[&str]) -> Result<Vec<String>> {
        let kill: Vec<String> = self
            .app_list_running()
            .await?
            .into_iter()
            .filter(|p| !OUR_APPS.contains(&p.as_str()) && !excludes.contains(&p.as_str()))
            .collect();
        for p in &kill {
            let _ = self.app_stop(p).await;
        }
        Ok(kill)
    }

    /// Poll until the foreground activity matches (`wait_activity`).
    pub async fn wait_activity(&self, activity: &str, timeout: f64) -> Result<bool> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            if let Ok(cur) = self.app_current().await {
                if cur.activity == activity {
                    return Ok(true);
                }
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// `ps -A` output (falling back to `ps` on devices lacking `-A`),
    /// CRLF-normalized (`_compat_shell_ps`).
    async fn compat_shell_ps(&self) -> Result<String> {
        let out = self.adb().shell(["ps", "-A"]).await?;
        let out = if out.trim().lines().count() <= 1 {
            self.adb().shell(["ps"]).await?
        } else {
            out
        };
        Ok(out.trim().replace("\r\n", "\n"))
    }

    /// The pid of a running package, if any (`_pidof_app`).
    async fn pidof_app(&self, package_name: &str) -> Result<Option<i64>> {
        let out = self.compat_shell_ps().await?;
        for line in out.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 9 {
                continue;
            }
            if fields.last().is_some_and(|name| *name == package_name) {
                return Ok(fields.get(1).and_then(|pid| pid.parse::<i64>().ok()));
            }
        }
        Ok(None)
    }

    // ---- misc ----------------------------------------------------------------

    /// Get, and optionally set, the default element wait timeout in seconds
    /// (`implicitly_wait`). A zero/omitted value only reads.
    pub fn implicitly_wait(&self, seconds: Option<f64>) -> f64 {
        if let Some(s) = seconds.filter(|v| *v != 0.0) {
            self.settings.lock().unwrap().wait_timeout = s;
        }
        self.settings.lock().unwrap().wait_timeout
    }

    /// Unlock the screen (`unlock`): if off, power on and swipe straight up.
    pub async fn unlock(&self) -> Result<()> {
        let info = self.info().await?;
        let on = info
            .get("screenOn")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !on {
            self.adb().shell(["input", "keyevent", "POWER"]).await?;
            self.swipe(0.5, 0.85, 0.5, 0.25, None).await?;
        }
        Ok(())
    }

    // ---- shell / file transfer -----------------------------------------------

    /// Run an adb shell command (`shell`).
    pub async fn shell(&self, cmd: impl Into<adbutils::utils::CmdArgs>) -> Result<String> {
        Ok(self.adb().shell(cmd).await?)
    }

    /// Push a local file to `dst` on the device with POSIX `mode` (e.g. `0o644`)
    /// (`push`).
    pub async fn push(
        &self,
        src: impl AsRef<std::path::Path>,
        dst: &str,
        mode: u32,
    ) -> Result<u64> {
        Ok(self
            .adb()
            .sync()
            .push(src.as_ref(), dst, mode, true)
            .await?)
    }

    /// Pull a remote file or directory from the device to `dst` (`pull`).
    pub async fn pull(&self, src: &str, dst: impl AsRef<std::path::Path>) -> Result<u64> {
        Ok(self.adb().sync().pull(src, dst.as_ref(), true).await?)
    }

    // ---- selector entry point ------------------------------------------------

    /// Build a [`UiObject`] from a selector (`d(**kwargs)` / `d.__call__`).
    /// When this handle is scoped to a secondary display, automatically sets
    /// `displayId` on the selector unless already specified.
    pub fn find(&self, mut selector: Selector) -> UiObject {
        if self.display_id != 0 && !selector.has_display_id() {
            selector = selector.display_id(self.display_id);
        }
        UiObject::new(self.clone(), selector)
    }
}

fn click_params(x: i64, y: i64, duration_ms: Option<i64>, display_id: i64) -> Value {
    match (duration_ms, display_id) {
        (None, 0) => json!([x, y]),
        (Some(ms), 0) => json!([x, y, ms]),
        (None, d) => json!([x, y, 100, d]),
        (Some(ms), d) => json!([x, y, ms, d]),
    }
}

fn swipe_params(fx: i64, fy: i64, tx: i64, ty: i64, steps: i64, display_id: i64) -> Value {
    if display_id == 0 {
        json!([fx, fy, tx, ty, steps])
    } else {
        json!([fx, fy, tx, ty, steps, display_id])
    }
}

fn inject_touch_params(action: i64, x: i64, y: i64, display_id: i64) -> Value {
    if display_id == 0 {
        json!([action, x, y, 0])
    } else {
        json!([action, x, y, 0, display_id])
    }
}

/// Connect to a device (defaulting to the sole connected one) and start the
/// server. Mirrors `connect_usb`.
pub async fn connect_usb(serial: Option<&str>) -> Result<Device> {
    connect_usb_with_timeout(serial, crate::server::LAUNCH_TIMEOUT).await
}

/// Connect to a device and start the server, bounding setup and startup by `timeout`.
pub async fn connect_usb_with_timeout(serial: Option<&str>, timeout: Duration) -> Result<Device> {
    if timeout.is_zero() {
        return Err(Error::Connect("connect timeout must be > 0".into()));
    }
    let fut = async {
        let client = adbutils::AdbClient::default();
        let dev = match serial {
            Some(s) => client.device(s),
            None => client.any_device().await?,
        };
        Device::connect_with_timeout(dev, DEFAULT_SERVER_PORT, timeout).await
    };
    match tokio::time::timeout(timeout, fut).await {
        Ok(res) => res,
        Err(_) => Err(Error::Connect(format!(
            "connect timed out after {timeout:?}"
        ))),
    }
}

/// Split `output` into `(display_id, body)` sections matching `header_re` (group `id`).
fn split_display_sections<'a>(output: &'a str, header_re: &Regex) -> Vec<(i64, &'a str)> {
    let matches: Vec<_> = header_re.find_iter(output).collect();
    let mut out = Vec::with_capacity(matches.len());
    for (idx, m) in matches.iter().enumerate() {
        let end = matches.get(idx + 1).map_or(output.len(), |n| n.start());
        let id = header_re
            .captures(m.as_str())
            .and_then(|c| c.name("id"))
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(-1);
        out.push((id, &output[m.end()..end]));
    }
    out
}

fn select_display_section<'a>(
    output: &'a str,
    header_re: &Regex,
    target_display: i64,
) -> Option<&'a str> {
    let sections = split_display_sections(output, header_re);
    if sections.is_empty() {
        return (target_display == 0).then_some(output);
    }
    sections
        .iter()
        .find(|(id, _)| *id == target_display)
        .map(|(_, body)| *body)
}

fn parse_resumed_activity(text: &str) -> Option<RunningAppInfo> {
    static RESUMED_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|[^a-zA-Z0-9_])(?:topResumedActivity=|mResumedActivity:|ResumedActivity:)[ \t]*ActivityRecord\{[ \t]*[0-9a-f]+[ \t]+(?:u-?\d+[ \t]+)?(?P<package>[^\s/]+)/(?P<activity>[^\s}]+)",
        )
        .unwrap()
    });
    static PROC_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"app=ProcessRecord\{[ \t]*[0-9a-f]+[ \t]+(?P<pid>\d+):(?P<process>[^\s/]+)")
            .unwrap()
    });

    let m = RESUMED_RE.captures(text)?;
    let package = m.name("package")?.as_str().to_string();
    let activity = m.name("activity")?.as_str().to_string();
    let mut pid = 0i64;
    let proc_prefix = format!("{package}:");
    for cap in PROC_RE.captures_iter(text) {
        let name = cap.name("process").map_or("", |x| x.as_str());
        if name == package || name.starts_with(&proc_prefix) {
            if let Some(p) = cap.name("pid").and_then(|x| x.as_str().parse::<i64>().ok()) {
                pid = p;
                break;
            }
        }
    }
    Some(RunningAppInfo {
        package,
        activity,
        pid,
    })
}

/// Parse the foreground app of `target_display` from `dumpsys activity activities`.
pub(crate) fn parse_foreground_app(output: &str, target_display: i64) -> Option<RunningAppInfo> {
    static DISPLAY_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^Display #(?P<id>\d+) \(activities from top to bottom\):").unwrap()
    });
    static TASK_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*\*?[ \t]*(?:Root)?Task\{").unwrap());
    static HIDDEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bvisible=false\b").unwrap());

    let section = select_display_section(output, &DISPLAY_RE, target_display)?;
    let mut split_iter = TASK_RE.split(section);
    let preamble = split_iter.next().unwrap_or("");
    let blocks: Vec<&str> = split_iter.collect();
    if !blocks.is_empty() {
        let headers: Vec<&str> = blocks
            .iter()
            .map(|b| b.split('\n').next().unwrap_or(""))
            .collect();
        let has_visibility = headers.iter().any(|h| h.contains("visible="));
        if has_visibility {
            let candidates: Vec<&str> = blocks
                .iter()
                .zip(headers.iter())
                .filter(|(_, h)| !HIDDEN_RE.is_match(h))
                .map(|(b, _)| *b)
                .collect();
            if candidates.is_empty() {
                return None;
            }
            for block in &candidates {
                if let Some(info) = parse_resumed_activity(block) {
                    return Some(info);
                }
            }
            return parse_resumed_activity(preamble);
        }
        if let Some(info) = parse_resumed_activity(blocks[0]) {
            return Some(info);
        }
    }
    parse_resumed_activity(section)
}

/// Parse the focused app of `target_display` from `dumpsys window displays`.
/// Works on Android 15+, where focus lines were removed from `dumpsys window windows`.
pub(crate) fn parse_window_focus(output: &str, target_display: i64) -> Option<RunningAppInfo> {
    static WIN_DISPLAY_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*Display: mDisplayId=(?P<id>\d+)[^\n]*").unwrap());
    static WIN_FOCUS_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)^[ \t]*mCurrentFocus=Window\{[ \t]*[0-9a-f]+[ \t]+(?:u-?\d+[ \t]+)?(?P<package>[^\s/}]+)/(?P<activity>[^\s}]+)\}",
        )
        .unwrap()
    });
    static FOCUSED_APP_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)^[ \t]*mFocusedApp=[^\n]*?ActivityRecord\{[ \t]*[0-9a-f]+[ \t]+(?:u-?\d+[ \t]+)?(?P<package>[^\s/}]+)/(?P<activity>[^\s}]+)",
        )
        .unwrap()
    });

    let section = select_display_section(output, &WIN_DISPLAY_RE, target_display)?;
    for re in [&*WIN_FOCUS_RE, &*FOCUSED_APP_RE] {
        if let Some(m) = re.captures(section) {
            return Some(RunningAppInfo {
                package: m.name("package")?.as_str().to_string(),
                activity: m.name("activity")?.as_str().to_string(),
                pid: 0,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_foreground_app_prefers_primary_visible_task() {
        let dump = r#"
Display #2 (activities from top to bottom):
  * Task{111 #2 type=standard visible=true}
    topResumedActivity=ActivityRecord{aaaa u0 com.other.app/.MainActivity t2}
    app=ProcessRecord{1234 9002:com.other.app/u0a101}
Display #0 (activities from top to bottom):
  * Task{222 #10 type=standard visible=false}
    mResumedActivity: ActivityRecord{bbbb u0 com.hidden.app/.OldActivity t10}
  * Task{333 #11 type=standard visible=true}
    topResumedActivity=ActivityRecord{cccc u0 com.example.app/.HomeActivity t11}
    app=ProcessRecord{5678 4321:com.example.app/u0a102}
"#;
        let info = parse_foreground_app(dump, 0).unwrap();
        assert_eq!(info.package, "com.example.app");
        assert_eq!(info.activity, ".HomeActivity");
        assert_eq!(info.pid, 4321);

        let vd = parse_foreground_app(dump, 2).unwrap();
        assert_eq!(vd.package, "com.other.app");
        assert_eq!(vd.pid, 9002);
    }

    #[test]
    fn parse_foreground_app_returns_none_when_all_hidden() {
        let dump = r#"
Display #0 (activities from top to bottom):
  * Task{222 #10 type=standard visible=false}
    mResumedActivity: ActivityRecord{bbbb u0 com.hidden.app/.OldActivity t10}
"#;
        assert!(parse_foreground_app(dump, 0).is_none());
    }

    #[test]
    fn parse_window_focus_handles_android15_displays_dump() {
        let dump = r#"
  Display: mDisplayId=2 (organized)
    mCurrentFocus=Window{1a2b u0 com.vd.app/.VdActivity}
  Display: mDisplayId=0 (organized)
    mCurrentFocus=Window{3c4d u0 NotificationShade}
    mFocusedApp=ActivityRecord{5e6f u0 com.android.settings/.Settings t12}
"#;
        let main = parse_window_focus(dump, 0).unwrap();
        assert_eq!(main.package, "com.android.settings");
        assert_eq!(main.activity, ".Settings");
        assert_eq!(main.pid, 0);

        let vd = parse_window_focus(dump, 2).unwrap();
        assert_eq!(vd.package, "com.vd.app");
        assert_eq!(vd.activity, ".VdActivity");
        assert!(parse_window_focus(dump, 9).is_none());
    }

    #[test]
    fn display_scoped_rpc_params_keep_display_zero_unchanged() {
        assert_eq!(click_params(10, 20, None, 0), json!([10, 20]));
        assert_eq!(click_params(10, 20, Some(500), 0), json!([10, 20, 500]));
        assert_eq!(click_params(10, 20, None, 5), json!([10, 20, 100, 5]));
        assert_eq!(click_params(10, 20, Some(500), 5), json!([10, 20, 500, 5]));
        assert_eq!(swipe_params(1, 2, 3, 4, 55, 0), json!([1, 2, 3, 4, 55]));
        assert_eq!(swipe_params(1, 2, 3, 4, 55, 5), json!([1, 2, 3, 4, 55, 5]));
        assert_eq!(inject_touch_params(0, 10, 20, 0), json!([0, 10, 20, 0]));
        assert_eq!(inject_touch_params(0, 10, 20, 5), json!([0, 10, 20, 0, 5]));
    }
}
