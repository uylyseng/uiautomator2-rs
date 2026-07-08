//! On-device server lifecycle. Port of `core.py` `BasicUiautomatorServer` +
//! `launch_uiautomator` + `MockAdbProcess`.
//!
//! Pushes `u2.jar` (MD5-gated), launches it via `app_process` as a long-lived
//! streamed shell, waits for `/ping`, and provides a `jsonrpc_call` with a single
//! stop→start→retry recovery cycle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adbutils::AdbDevice;
use md5::{Digest, Md5};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::errors::{Error, Result};
use crate::jsonrpc;

/// Embedded uiautomator2 server jar (v0.4.0).
static U2_JAR: &[u8] = include_bytes!("../assets/u2.jar");

const REMOTE_JAR: &str = "/data/local/tmp/u2.jar";
const MAIN_CLASS: &str = "com.wetest.uia2.Main";
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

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
    proc: Mutex<Option<ServerProc>>,
}

impl Server {
    /// Create and start the server (mirrors `BasicUiautomatorServer.__init__`).
    pub async fn connect(dev: AdbDevice, port: u16) -> Result<Self> {
        let server = Self {
            dev,
            port,
            proc: Mutex::new(None),
        };
        server.start().await?;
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

    /// Ensure the jar is present and the server is running (`start_uiautomator`).
    pub async fn start(&self) -> Result<()> {
        self.setup_jar().await?;
        // Drop a finished process handle.
        {
            let mut guard = self.proc.lock().await;
            if let Some(p) = guard.as_ref() {
                if p.done.load(Ordering::Relaxed) {
                    *guard = None;
                }
            }
        }
        if !jsonrpc::ping(&self.dev, self.port).await {
            self.launch().await?;
            self.wait_ready().await?;
        }
        Ok(())
    }

    /// Push the jar if the device copy's MD5 differs (`_setup_jar`).
    async fn setup_jar(&self) -> Result<()> {
        if self.check_device_jar_hash().await {
            return Ok(());
        }
        self.dev
            .sync()
            .push_bytes(U2_JAR, REMOTE_JAR, 0o644)
            .await?;
        Ok(())
    }

    /// True if the on-device jar's MD5 matches the embedded one
    /// (`_check_device_file_hash`).
    async fn check_device_jar_hash(&self) -> bool {
        let mut hasher = Md5::new();
        hasher.update(U2_JAR);
        let local = format!("{:x}", hasher.finalize());

        // toybox md5sum, falling back to md5.
        let out = match self.dev.shell(["toybox", "md5sum", REMOTE_JAR]).await {
            Ok(o) => o,
            Err(_) => match self.dev.shell(["md5", REMOTE_JAR]).await {
                Ok(o) => o,
                Err(_) => return false,
            },
        };
        out.contains(&local)
    }

    /// Launch the jar as a streamed shell and start draining its output
    /// (`launch_uiautomator` + `MockAdbProcess`).
    async fn launch(&self) -> Result<()> {
        let cmd = format!(
            "CLASSPATH={REMOTE_JAR} app_process / {MAIN_CLASS} -p {}",
            self.port
        );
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
    async fn wait_ready(&self) -> Result<()> {
        let deadline = Instant::now() + LAUNCH_TIMEOUT;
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
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Stop the server (`stop_uiautomator`). Kills the process and drops the
    /// streaming shell.
    pub async fn stop(&self) -> Result<()> {
        // Kill the on-device process, then abort the reader (drops the socket).
        let _ = self.dev.shell(format!("pkill -f {MAIN_CLASS}")).await;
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
}
