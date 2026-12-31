//! On-device server lifecycle. Port of `core.py` `BasicUiautomatorServer` +
//! `launch_uiautomator` + `MockAdbProcess`.
//!
//! Pushes `u2.apk` (MD5-gated), launches it via `app_process` as a long-lived
//! streamed shell (`com.github.uiautomator2.Console`), waits for `/ping`, and
//! provides a `jsonrpc_call` with a single stop→start→retry recovery cycle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adbutils::AdbDevice;
use md5::{Digest, Md5};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::errors::{Error, Result};
use crate::jsonrpc;

/// Bundled `u2.apk` version (matches `openatx/uiautomator2` release tag `u2-0.5.12`).
pub const U2_APK_VERSION: &str = "0.5.12";

/// Embedded unified uiautomator2 server + AdbKeyboard APK (`u2.apk` v0.5.12).
pub(crate) static U2_APK: &[u8] = include_bytes!("../assets/u2.apk");

/// Default device path for `u2.apk` (overridable via `U2_APK_PATH`).
pub const DEFAULT_REMOTE_APK: &str = "/data/local/tmp/u2.apk";

/// Fallback device path used when pushing to [`DEFAULT_REMOTE_APK`] fails with
/// a device-side push rejection (stale/unwritable file or risk-control rule).
pub const FALLBACK_REMOTE_APK: &str = "/data/local/tmp/u2dir/u2.apk";

/// Android package name installed by `u2.apk` (hosts `AdbKeyboard`).
pub const HELPER_PACKAGE: &str = "com.github.uiautomator2";

/// Java entrypoint class launched via `app_process`.
pub const MAIN_CLASS: &str = "com.github.uiautomator2.Console";

/// Default server connect/launch timeout.
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Resolve the on-device `u2.apk` path, honoring `U2_APK_PATH` when set and non-empty.
pub fn remote_apk_path() -> String {
    remote_apk_path_from(std::env::var("U2_APK_PATH").ok().as_deref())
}

fn remote_apk_path_from(env_val: Option<&str>) -> String {
    env_val
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_REMOTE_APK)
        .to_string()
}

/// Build the `app_process` command to launch the server APK on `port`.
fn launch_command(remote_apk: &str, port: u16) -> String {
    let escaped = remote_apk.replace('\'', "'\\''");
    format!("CLASSPATH='{escaped}' app_process / {MAIN_CLASS} -p {port}")
}

/// Return the parent directory of a POSIX device path, if any.
pub fn parent_dir(path: &str) -> Option<&str> {
    let idx = path.rfind('/')?;
    if idx == 0 {
        None
    } else {
        Some(&path[..idx])
    }
}

/// True when `err` represents a device-side adb sync push rejection (`FAIL` or
/// incomplete push) rather than a transport disconnect or timeout.
fn is_push_failure(err: &Error) -> bool {
    match err {
        Error::Adb(adbutils::AdbError::Adb(msg)) => {
            let trimmed = msg.trim();
            trimmed == "FAIL" || trimmed.starts_with("Push not complete")
        }
        _ => false,
    }
}

/// A running server process (the held streaming shell + its drained output).
struct ServerProc {
    output: Arc<Mutex<Vec<u8>>>,
    done: Arc<AtomicBool>,
    reader: tokio::task::JoinHandle<()>,
}

/// Manages the on-device uiautomator2 server for one device/port.
pub struct Server {
    dev: AdbDevice,
    port: u16,
    apk_path: String,
    use_fallback: AtomicBool,
    proc: Mutex<Option<ServerProc>>,
}

impl Server {
    /// Create and start the server with the default 30 s timeout
    /// (mirrors `BasicUiautomatorServer.__init__`).
    pub async fn connect(dev: AdbDevice, port: u16) -> Result<Self> {
        Self::connect_with_timeout(dev, port, LAUNCH_TIMEOUT).await
    }

    /// Create and start the server, bounding setup and readiness wait by `timeout`.
    pub async fn connect_with_timeout(
        dev: AdbDevice,
        port: u16,
        timeout: Duration,
    ) -> Result<Self> {
        let server = Self {
            dev,
            port,
            apk_path: remote_apk_path(),
            use_fallback: AtomicBool::new(false),
            proc: Mutex::new(None),
        };
        server.start_with_timeout(timeout).await?;
        Ok(server)
    }

    /// The underlying adb device handle.
    pub fn device(&self) -> &AdbDevice {
        &self.dev
    }

    /// The server port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The target path of `u2.apk` on the device.
    pub fn apk_path(&self) -> &str {
        if self.use_fallback.load(Ordering::Acquire) {
            FALLBACK_REMOTE_APK
        } else {
            &self.apk_path
        }
    }

    /// Ensure `u2.apk` is present and the server is running (`start_uiautomator`).
    pub async fn start(&self) -> Result<()> {
        self.start_with_timeout(LAUNCH_TIMEOUT).await
    }

    /// Ensure `u2.apk` is present and the server is running within `timeout`.
    pub async fn start_with_timeout(&self, timeout: Duration) -> Result<()> {
        if timeout.is_zero() {
            return Err(Error::Connect("connect timeout must be > 0".into()));
        }
        let fut = async {
            let sync = self.dev.sync();
            let target_apk = self.apk_path().to_string();
            let (alive, stat_res) = tokio::join!(
                jsonrpc::ping(&self.dev, self.port),
                sync.stat(&target_apk),
            );
            let apk_matches = matches!(
                &stat_res,
                Ok(info)
                    if info.mode & 0o040000 == 0
                        && info.mtime.is_some()
                        && u64::from(info.size) == U2_APK.len() as u64
            );
            if alive && apk_matches {
                return Ok(());
            }
            if !apk_matches {
                self.setup_apk_with_stat(&target_apk, stat_res.ok()).await?;
            }
            // Drop a finished process handle.
            {
                let mut guard = self.proc.lock().await;
                if let Some(p) = guard.as_ref() {
                    if p.done.load(Ordering::Relaxed) {
                        *guard = None;
                    }
                }
            }
            if !alive {
                self.launch().await?;
                self.wait_ready(timeout).await?;
            }
            Ok(())
        };
        match tokio::time::timeout(timeout, fut).await {
            Ok(res) => res,
            Err(_) => Err(Error::LaunchUiAutomation(format!(
                "server start timed out after {timeout:?}"
            ))),
        }
    }

    /// Push `u2.apk` when missing or mismatched in size (`_setup_apk`), retrying
    /// once after removing a stale target and falling back to [`FALLBACK_REMOTE_APK`]
    /// when [`DEFAULT_REMOTE_APK`] keeps rejecting pushes. An explicit `U2_APK_PATH`
    /// is never silently replaced.
    async fn setup_apk_with_stat(
        &self,
        target_path: &str,
        stat: Option<adbutils::proto::FileInfo>,
    ) -> Result<()> {
        match self.install_apk(target_path, stat).await {
            Ok(()) => Ok(()),
            Err(err) if is_push_failure(&err) => {
                if target_path != DEFAULT_REMOTE_APK {
                    return Err(Error::Adb(adbutils::AdbError::Adb(format!(
                        "failed to push u2.apk to {target_path} ({err}); set U2_APK_PATH to a writable path on the device"
                    ))));
                }
                log::warn!(
                    "push u2.apk to {target_path} failed ({err}), trying {FALLBACK_REMOTE_APK} instead"
                );
                let fallback_stat = self.dev.sync().stat(FALLBACK_REMOTE_APK).await.ok();
                match self.install_apk(FALLBACK_REMOTE_APK, fallback_stat).await {
                    Ok(()) => {
                        self.use_fallback.store(true, Ordering::Release);
                        Ok(())
                    }
                    Err(ferr) if is_push_failure(&ferr) => {
                        Err(Error::Adb(adbutils::AdbError::Adb(format!(
                            "failed to push u2.apk to {target_path} and {FALLBACK_REMOTE_APK} ({ferr}); set U2_APK_PATH to a writable path on the device"
                        ))))
                    }
                    Err(ferr) => Err(ferr),
                }
            }
            Err(err) => Err(err),
        }
    }

    async fn install_apk(
        &self,
        target_path: &str,
        stat: Option<adbutils::proto::FileInfo>,
    ) -> Result<()> {
        if let Some(info) = stat {
            if info.mode & 0o040000 != 0 {
                log::warn!("{target_path} is a directory on device, removing it");
                let _ = self.dev.shell(["rm", "-rf", target_path]).await;
            } else if info.mtime.is_some() && u64::from(info.size) == U2_APK.len() as u64 {
                return Ok(());
            }
        } else if self.check_device_apk_hash(target_path).await {
            return Ok(());
        }
        if let Some(parent) = parent_dir(target_path) {
            let _ = self.dev.shell(["mkdir", "-p", parent]).await;
        }
        match self.dev.sync().push_bytes(U2_APK, target_path, 0o644).await {
            Ok(_) => Ok(()),
            Err(e) => {
                let err = Error::Adb(e);
                if !is_push_failure(&err) {
                    return Err(err);
                }
                log::debug!("push to {target_path} failed ({err}), removing target and retrying");
                let _ = self.dev.shell(["rm", "-rf", target_path]).await;
                self.dev
                    .sync()
                    .push_bytes(U2_APK, target_path, 0o644)
                    .await?;
                Ok(())
            }
        }
    }

    /// True if the on-device APK's MD5 matches the embedded one
    /// (`_check_device_file_hash`).
    async fn check_device_apk_hash(&self, target_path: &str) -> bool {
        let mut hasher = Md5::new();
        hasher.update(U2_APK);
        let local = format!("{:x}", hasher.finalize());
        // toybox md5sum, falling back to md5.
        let out = match self.dev.shell(["toybox", "md5sum", target_path]).await {
            Ok(o) => o,
            Err(_) => match self.dev.shell(["md5", target_path]).await {
                Ok(o) => o,
                Err(_) => return false,
            },
        };
        out.contains(&local)
    }

    /// Launch `u2.apk` as a streamed shell and start draining its output
    /// (`launch_uiautomator` + `MockAdbProcess`).
    async fn launch(&self) -> Result<()> {
        let cmd = launch_command(self.apk_path(), self.port);
        let mut conn = self.dev.shell_stream(cmd).await?;

        let output = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(AtomicBool::new(false));
        let output_task = output.clone();
        let done_task = done.clone();
        let reader = tokio::spawn(async move {
            loop {
                match conn.read(1024).await {
                    Ok(chunk) if !chunk.is_empty() => {
                        output_task.lock().await.extend_from_slice(&chunk);
                    }
                    _ => break, // EOF or error
                }
            }
            done_task.store(true, Ordering::Relaxed);
        });

        *self.proc.lock().await = Some(ServerProc {
            output,
            done,
            reader,
        });
        Ok(())
    }

    /// Poll `/ping` until ready, watching the process output for failures
    /// (`_wait_app_process_ready`).
    async fn wait_ready(&self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let (buffer, finished) = {
                let guard = self.proc.lock().await;
                match guard.as_ref() {
                    Some(p) => (
                        String::from_utf8_lossy(&p.output.lock().await).into_owned(),
                        p.done.load(Ordering::Relaxed),
                    ),
                    None => (String::new(), true),
                }
            };
            if buffer.contains("already registered") {
                return Err(Error::AccessibilityServiceAlreadyRegistered(buffer));
            }
            if finished {
                return Err(Error::LaunchUiAutomation(format!(
                    "server quit unexpectedly: {buffer}"
                )));
            }
            if jsonrpc::ping(&self.dev, self.port).await {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::LaunchUiAutomation(format!(
                    "server not ready: {buffer}"
                )));
            }
            tokio::time::sleep(Duration::from_millis(75)).await;
        }
    }

    /// Stop the server (`stop_uiautomator`). Kills only the process matching this port
    /// and drops the streaming shell.
    pub async fn stop(&self) -> Result<()> {
        let pattern = format!("{MAIN_CLASS} -p {}($| )", self.port);
        let _ = self.dev.shell(format!("pkill -f '{pattern}'")).await;
        if let Some(p) = self.proc.lock().await.take() {
            p.reader.abort();
        }
        Ok(())
    }

    /// JSON-RPC call with one stop→start→retry recovery on transport failure
    /// (`jsonrpc_call`, `core.py:328-336`).
    pub async fn jsonrpc_call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        match jsonrpc::jsonrpc_call(&self.dev, self.port, method, params.clone(), timeout).await {
            Ok(v) => Ok(v),
            Err(
                e @ (Error::Http(_) | Error::HttpTimeout(_) | Error::UiAutomationNotConnected(_)),
            ) => {
                log::warn!("jsonrpc transport error, recovering: {e}");
                self.reconnect_if_remote().await;
                self.stop().await?;
                self.start().await?;
                jsonrpc::jsonrpc_call(&self.dev, self.port, method, params, timeout).await
            }
            Err(e) => Err(e),
        }
    }

    /// Check server liveness (`_check_alive`).
    pub async fn is_alive(&self) -> bool {
        jsonrpc::ping(&self.dev, self.port).await
    }

    /// Best-effort reconnect for remote TCP serials (`ip:port`) after an adb
    /// transport drop or `adb kill-server`.
    async fn reconnect_if_remote(&self) {
        let Some(serial) = self.dev.serial() else {
            return;
        };
        if !is_remote_tcp_serial(serial) {
            return;
        }
        let client = adbutils::AdbClient::default();
        let _ = client.connect(serial, Some(Duration::from_secs(5))).await;
    }
}

fn is_remote_tcp_serial(serial: &str) -> bool {
    let Some((host, port)) = serial.rsplit_once(':') else {
        return false;
    };
    host.parse::<std::net::Ipv4Addr>().is_ok() && port.parse::<u16>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_apk_path_defaults_and_overrides() {
        assert_eq!(remote_apk_path_from(None), DEFAULT_REMOTE_APK);
        assert_eq!(remote_apk_path_from(Some("")), DEFAULT_REMOTE_APK);
        assert_eq!(
            remote_apk_path_from(Some("/data/local/tmp/u2dir/u2.apk")),
            "/data/local/tmp/u2dir/u2.apk"
        );
    }

    #[test]
    fn launch_command_quotes_path_and_uses_console_main() {
        assert_eq!(
            launch_command("/data/local/tmp/u2.apk", 9008),
            "CLASSPATH='/data/local/tmp/u2.apk' app_process / com.github.uiautomator2.Console -p 9008"
        );
        assert_eq!(
            launch_command("/data/local/tmp/dir with space/u2'test.apk", 9009),
            "CLASSPATH='/data/local/tmp/dir with space/u2'\\''test.apk' app_process / com.github.uiautomator2.Console -p 9009"
        );
    }

    #[test]
    fn parent_dir_handles_nested_and_root_paths() {
        assert_eq!(
            parent_dir("/data/local/tmp/u2.apk"),
            Some("/data/local/tmp")
        );
        assert_eq!(parent_dir("/u2.apk"), None);
        assert_eq!(parent_dir("u2.apk"), None);
    }

    #[test]
    fn detects_remote_tcp_serials() {
        assert!(is_remote_tcp_serial("127.0.0.1:16384"));
        assert!(is_remote_tcp_serial("192.168.1.50:5555"));
        assert!(!is_remote_tcp_serial("emulator-5554"));
        assert!(!is_remote_tcp_serial("ABCDEF123456"));
        assert!(!is_remote_tcp_serial("127.0.0.1:notaport"));
    }

    #[test]
    fn classifies_push_failures_only() {
        assert!(is_push_failure(&Error::Adb(adbutils::AdbError::Adb(
            "FAIL".into()
        ))));
        assert!(is_push_failure(&Error::Adb(adbutils::AdbError::Adb(
            " FAIL \n".into()
        ))));
        assert!(is_push_failure(&Error::Adb(adbutils::AdbError::Adb(
            "Push not complete, expect pushed 10, actually pushed 0".into()
        ))));
        assert!(!is_push_failure(&Error::Adb(adbutils::AdbError::Adb(
            "device 'abc' not found".into()
        ))));
        assert!(!is_push_failure(&Error::HttpTimeout("timeout".into())));
    }
}
