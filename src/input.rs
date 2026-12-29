//! IME text input via the AdbKeyboard. Port of `uiautomator2/_input.py`.
//!
//! Installs a custom keyboard APK and drives it with `am broadcast` intents,
//! base64-encoding text so arbitrary Unicode goes through reliably.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use base64::Engine;
use regex::Regex;

use crate::device::Device;
use crate::errors::{Error, Result};
use crate::selector::Selector;
use crate::server::{HELPER_PACKAGE as IME_PACKAGE, U2_APK, U2_APK_VERSION};

const IME_ID: &str = "com.github.uiautomator2/.AdbKeyboard";
const ACTION_INPUT: &str = "ADB_KEYBOARD_INPUT_TEXT";
const ACTION_CLEAR: &str = "ADB_KEYBOARD_CLEAR_TEXT";
const ACTION_HIDE: &str = "ADB_KEYBOARD_HIDE";
const ACTION_EDITOR_CODE: &str = "ADB_KEYBOARD_EDITOR_CODE";
const ACTION_SMART_ENTER: &str = "ADB_KEYBOARD_SMART_ENTER";

/// An IME editor action for [`Device::send_action`] (`send_action`).
/// Named variants map to their `EditorInfo` IME action codes.
#[derive(Debug, Clone, Copy)]
pub enum EditorAction {
    /// `IME_ACTION_GO` (2).
    Go,
    /// `IME_ACTION_SEARCH` (3).
    Search,
    /// `IME_ACTION_SEND` (4).
    Send,
    /// `IME_ACTION_NEXT` (5).
    Next,
    /// `IME_ACTION_DONE` (6).
    Done,
    /// `IME_ACTION_PREVIOUS` (7).
    Previous,
    /// A raw editor action code.
    Code(i64),
    /// Let the keyboard pick a sensible default (`ADB_KEYBOARD_SMART_ENTER`).
    SmartEnter,
}

impl EditorAction {
    /// The numeric editor code, or `None` for [`SmartEnter`](Self::SmartEnter).
    fn code(self) -> Option<i64> {
        match self {
            EditorAction::Go => Some(2),
            EditorAction::Search => Some(3),
            EditorAction::Send => Some(4),
            EditorAction::Next => Some(5),
            EditorAction::Done => Some(6),
            EditorAction::Previous => Some(7),
            EditorAction::Code(c) => Some(c),
            EditorAction::SmartEnter => None,
        }
    }
}

impl Device {
    /// Enable (or disable) the AdbKeyboard IME, installing it if needed
    /// (`set_input_ime`).
    pub async fn set_input_ime(&self, enable: bool) -> Result<()> {
        if !enable {
            // Restore the previous default is out of scope; just disable ours.
            self.adb().shell(["ime", "disable", IME_ID]).await?;
            return Ok(());
        }
        let list = self.adb().shell(["ime", "list", "-s", "-a"]).await?;
        let installed_ver = self
            .adb()
            .app_info(IME_PACKAGE)
            .await
            .ok()
            .flatten()
            .and_then(|i| i.version_name);
        if !list.contains(IME_ID) || installed_ver.as_deref() != Some(U2_APK_VERSION) {
            self.setup_ime().await?;
        }
        if self.current_ime().await? == IME_ID {
            return Ok(());
        }
        self.adb().shell(["ime", "enable", IME_ID]).await?;
        self.adb().shell(["ime", "set", IME_ID]).await?;
        self.adb()
            .shell(["settings", "put", "secure", "default_input_method", IME_ID])
            .await?;
        self.wait_ime_ready().await
    }

    async fn setup_ime(&self) -> Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        // Unique temp filename per task/device so concurrent installs don't collide.
        let serial_tag: String = self
            .adb()
            .serial()
            .unwrap_or("dev")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "u2-adbkeyboard-{}-{seq}-{serial_tag}.apk",
            std::process::id()
        ));
        tokio::fs::write(&path, U2_APK).await?;
        let path_str = path.to_string_lossy().into_owned();
        let res = match self
            .adb()
            .install(&path_str, true, true, &["-r", "-t"])
            .await
        {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = self.adb().shell(["pm", "uninstall", IME_PACKAGE]).await;
                self.adb()
                    .install(&path_str, true, true, &["-r", "-t"])
                    .await
            }
        };
        let _ = tokio::fs::remove_file(&path).await;
        res?;
        // Wait for the IME service to register (mirrors upstream `_setup_ime`).
        for _ in 0..10 {
            if let Ok(list) = self.adb().shell(["ime", "list", "-s", "-a"]).await {
                if list.contains(IME_ID) {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Err(Error::InputIme("install AdbKeyboard ime failed".into()))
    }

    async fn wait_ime_ready(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let cur = self.current_ime().await?;
            if cur == IME_ID {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::InputIme(format!("IME not ready, current={cur}")));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The current default IME id (`current_ime`).
    pub async fn current_ime(&self) -> Result<String> {
        Ok(self
            .adb()
            .shell(["settings", "get", "secure", "default_input_method"])
            .await?
            .trim()
            .to_string())
    }

    /// Send `am broadcast -a <action>` with the given string extras, asserting
    /// the broadcast succeeded (`result=-1`). Mirrors `_must_broadcast`.
    async fn broadcast(&self, action: &str, extras: &[(&str, &str)]) -> Result<String> {
        static RESULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"result=(-?\d+)").unwrap());
        static DATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"data="([^"]*)""#).unwrap());

        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut cmd: Vec<String> =
                vec!["am".into(), "broadcast".into(), "-a".into(), action.into()];
            for (k, v) in extras {
                cmd.push("--es".into());
                cmd.push((*k).into());
                cmd.push((*v).into());
            }
            let out = self.adb().shell(cmd).await?;
            let code = RESULT
                .captures(&out)
                .and_then(|c| c[1].parse::<i64>().ok())
                .unwrap_or(0);
            if code == -1 {
                let data = DATA
                    .captures(&out)
                    .map(|c| c[1].to_string())
                    .unwrap_or_default();
                return Ok(data);
            }
            if attempt >= 3 {
                return Err(Error::AdbBroadcast(format!("{action} failed: {out}")));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Type `text` via the IME (`send_keys`). Ensures AdbKeyboard is active,
    /// base64-encodes the text, then hides the keyboard. Falls back to the
    /// JSON-RPC `setText` on a focused field if broadcasting fails.
    pub async fn ime_send_keys(&self, text: &str) -> Result<()> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        let res = async {
            self.set_input_ime(true).await?;
            self.broadcast(ACTION_INPUT, &[("text", &b64)]).await?;
            let _ = self.broadcast(ACTION_HIDE, &[]).await;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => Ok(()),
            Err(Error::AdbBroadcast(_)) => {
                // Fallback: set text on the focused element via JSON-RPC.
                self.find(Selector::new().focused(true))
                    .set_text(text)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    /// Clear the focused field via the IME (`clear_text`).
    pub async fn ime_clear_text(&self) -> Result<()> {
        self.set_input_ime(true).await?;
        self.broadcast(ACTION_CLEAR, &[]).await?;
        Ok(())
    }

    /// Hide the soft keyboard (`hide_keyboard`).
    pub async fn hide_keyboard(&self) -> Result<()> {
        self.set_input_ime(true).await?;
        self.broadcast(ACTION_HIDE, &[]).await?;
        Ok(())
    }

    /// Clear the focused input text without switching the global IME.
    /// Uses `clearInputText` on display 0 and `set_text("")` on secondary displays.
    pub async fn clear_text_focused(&self) -> Result<()> {
        if self.display_id() != 0 {
            self.find(Selector::new().focused(true)).set_text("").await
        } else {
            self.jsonrpc("clearInputText", serde_json::json!([]))
                .await?;
            Ok(())
        }
    }

    /// Type `text` via clipboard + `pasteClipboard` on display 0, verifying
    /// clipboard write and restoring the previous clipboard afterward.
    /// On secondary displays, avoids touching the global clipboard/IME: sends
    /// printable ASCII through `send_text` (clearing first and falling back to
    /// `set_text`), or uses `set_text` directly otherwise.
    pub async fn send_keys_clipboard(&self, text: &str) -> Result<()> {
        if self.display_id() != 0 {
            let field = self.find(Selector::new().focused(true));
            let is_printable_ascii = text.bytes().all(|b| (0x20..=0x7e).contains(&b));
            if is_printable_ascii {
                field.set_text("").await?;
                if self.send_text(text).await.unwrap_or(false) {
                    return Ok(());
                }
            }
            return field.set_text(text).await;
        }
        let previous = self.clipboard().await.unwrap_or_default();
        self.set_clipboard(text, None).await?;
        let paste_res = match self.clipboard().await {
            Ok(actual) if actual == text => self.jsonrpc("pasteClipboard", serde_json::json!([])).await,
            Ok(_) => Err(Error::InputIme("setClipboard failed".into())),
            Err(e) => Err(e),
        };
        if paste_res.is_ok() && !text.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                if let Ok(val) = self
                    .jsonrpc(
                        "getText",
                        serde_json::json!([Selector::new().focused(true).to_value()]),
                    )
                    .await
                {
                    if val.as_str().is_some_and(|s| s.contains(text)) {
                        break;
                    }
                }
                if Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        let _ = self.set_clipboard(&previous, None).await;
        paste_res?;
        Ok(())
    }

    /// Trigger an IME editor action such as search/go/done (`send_action`).
    /// On display 0, activates AdbKeyboard and sends the broadcast. On secondary
    /// displays, only the default action (`SmartEnter` or `Code(0)`) is allowed
    /// and is routed through `sendAction(0, display_id)` without switching IME.
    pub async fn send_action(&self, action: EditorAction) -> Result<()> {
        if self.display_id() != 0 {
            match action {
                EditorAction::SmartEnter | EditorAction::Code(0) => {
                    self.jsonrpc("sendAction", serde_json::json!([0, self.display_id()]))
                        .await?;
                    return Ok(());
                }
                other => {
                    return Err(Error::InputIme(format!(
                        "send_action on secondary display only supports SmartEnter or Code(0), got {other:?}"
                    )));
                }
            }
        }
        self.set_input_ime(true).await?;
        match action.code() {
            Some(code) => {
                self.broadcast(ACTION_EDITOR_CODE, &[("code", &code.to_string())])
                    .await?;
            }
            None => {
                self.broadcast(ACTION_SMART_ENTER, &[]).await?;
            }
        }
        Ok(())
    }
}
