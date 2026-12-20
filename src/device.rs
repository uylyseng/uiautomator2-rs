//! The high-level `Device`. Port of `uiautomator2/__init__.py` (`_Device` +
//! `_AppMixIn`), delegating to three backends: JSON-RPC (on-device server),
//! `adb_device` (the `adbutils` handle), and `shell`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adbutils::AdbDevice;
use image::RgbImage;
use serde_json::{json, Value};

use crate::errors::{Error, Result};
use crate::proto::{DEFAULT_SERVER_PORT, HTTP_TIMEOUT, SCROLL_STEPS};
use crate::selector::Selector;
use crate::server::Server;
use crate::settings::Settings;
use crate::uiobject::UiObject;

/// Our own on-device helper packages, never touched by bulk app operations.
const OUR_APPS: [&str; 2] = ["com.github.uiautomator", "com.github.uiautomator.test"];

/// A connected device with the uiautomator2 server running.
#[derive(Clone)]
pub struct Device {
    server: Arc<Server>,
    settings: Arc<Mutex<Settings>>,
}

impl Device {
    /// Wrap a started server.
    pub(crate) fn new(server: Server) -> Self {
        Self {
            server: Arc::new(server),
            settings: Arc::new(Mutex::new(Settings::default())),
        }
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

    /// Screen size in pixels (`window_size`), via adb.
    pub async fn window_size(&self) -> Result<(u32, u32)> {
        let ws = self.adb().window_size(None).await?;
        Ok((ws.width, ws.height))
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
        self.jsonrpc("click", json!([ax, ay])).await?;
        Ok(())
    }

    /// Double tap (`double_click`).
    pub async fn double_click(&self, x: f64, y: f64, duration: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc("touchDown", json!([ax, ay])).await?;
        tokio::time::sleep(Duration::from_secs_f64(duration)).await;
        self.jsonrpc("touchUp", json!([ax, ay])).await?;
        self.jsonrpc("click", json!([ax, ay])).await?;
        Ok(())
    }

    /// Long press at (x, y) for `duration` seconds (`long_click`).
    pub async fn long_click(&self, x: f64, y: f64, duration: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc("click", json!([ax, ay, (duration * 1000.0) as i64]))
            .await?;
        Ok(())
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
        let (afx, afy) = self.abs_pos(fx, fy).await?;
        let (atx, aty) = self.abs_pos(tx, ty).await?;
        let steps = duration
            .map(|d| (d * 200.0) as i64)
            .unwrap_or(SCROLL_STEPS as i64);
        self.jsonrpc("swipe", json!([afx, afy, atx, aty, steps]))
            .await?;
        Ok(())
    }

    /// Drag from (sx, sy) to (ex, ey) (`drag`).
    pub async fn drag(&self, sx: f64, sy: f64, ex: f64, ey: f64, duration: f64) -> Result<()> {
        let (asx, asy) = self.abs_pos(sx, sy).await?;
        let (aex, aey) = self.abs_pos(ex, ey).await?;
        self.jsonrpc(
            "drag",
            json!([asx, asy, aex, aey, (duration * 200.0) as i64]),
        )
        .await?;
        Ok(())
    }

    /// Swipe through a sequence of points (`swipe_points`).
    pub async fn swipe_points(&self, points: &[(i64, i64)], duration: f64) -> Result<()> {
        let flat: Vec<i64> = points.iter().flat_map(|&(x, y)| [x, y]).collect();
        let steps = (duration * 200.0) as i64;
        self.jsonrpc("swipePoints", json!([flat, steps])).await?;
        Ok(())
    }

    /// Press a key code (`press`, int form → `pressKeyCode`).
    pub async fn press_code(&self, key_code: i64) -> Result<()> {
        self.jsonrpc("pressKeyCode", json!([key_code])).await?;
        Ok(())
    }

    /// Press a named key (`press`, str form → `pressKey`, e.g. `"home"`, `"back"`).
    pub async fn press(&self, key: &str) -> Result<()> {
        self.jsonrpc("pressKey", json!([key])).await?;
        Ok(())
    }

    /// `input keyevent <v>` via adb shell (`keyevent`).
    pub async fn keyevent(&self, v: &str) -> Result<()> {
        self.adb().keyevent(v).await?;
        Ok(())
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

    /// `injectInputEvent(action, x, y, 0)` — DOWN=0, UP=1, MOVE=2.
    async fn inject_touch(&self, action: i64, x: f64, y: f64) -> Result<()> {
        let (ax, ay) = self.abs_pos(x, y).await?;
        self.jsonrpc("injectInputEvent", json!([action, ax, ay, 0]))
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

    /// Screenshot (`takeScreenshot`, base64 JPEG), falling back to adb screencap.
    pub async fn screenshot(&self) -> Result<RgbImage> {
        match self.jsonrpc("takeScreenshot", json!([1, 80])).await {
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
            _ => Ok(self.adb().screenshot(None, true).await?),
        }
    }

    /// Dump the window hierarchy XML (`dumpWindowHierarchy`), retried 3× on empty.
    pub async fn dump_hierarchy(&self, compressed: bool, max_depth: i64) -> Result<String> {
        for _ in 0..3 {
            let v = self
                .jsonrpc("dumpWindowHierarchy", json!([compressed, max_depth]))
                .await?;
            if let Some(s) = v.as_str() {
                if !s.is_empty() {
                    return Ok(s.to_string());
                }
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
    pub async fn app_current(&self) -> Result<adbutils::RunningAppInfo> {
        Ok(self.adb().app_current().await?)
    }

    /// Start an app (`app_start`).
    pub async fn app_start(&self, package_name: &str, activity: Option<&str>) -> Result<()> {
        self.adb().app_start(package_name, activity).await?;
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

    /// Unlock the screen (`unlock`): if off, power on and swipe diagonally.
    pub async fn unlock(&self) -> Result<()> {
        let info = self.info().await?;
        let on = info
            .get("screenOn")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !on {
            self.adb().shell(["input", "keyevent", "POWER"]).await?;
            self.swipe(0.1, 0.9, 0.9, 0.1, None).await?;
        }
        Ok(())
    }

    // ---- selector entry point ------------------------------------------------

    /// Build a [`UiObject`] from a selector (`d(**kwargs)` / `d.__call__`).
    pub fn find(&self, selector: Selector) -> UiObject {
        UiObject::new(self.clone(), selector)
    }
}

/// Connect to a device (defaulting to the sole connected one) and start the
/// server. Mirrors `connect_usb`.
pub async fn connect_usb(serial: Option<&str>) -> Result<Device> {
    let client = adbutils::AdbClient::default();
    let dev = match serial {
        Some(s) => client.device(s),
        None => client.any_device().await?,
    };
    Device::connect(dev, DEFAULT_SERVER_PORT).await
}
