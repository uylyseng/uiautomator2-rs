//! Screen recording. Port of `uiautomator2/screenrecord.py`, plus a working
//! native fallback.
//!
//! The Python module streams **minicap** JPEG frames over a WebSocket and muxes
//! them client-side. That endpoint is served by the legacy atx-agent, **not** by
//! the `u2.jar` server this crate launches — so the minicap client here
//! ([`minicap_frames`](Device::minicap_frames)) is best-effort and only works
//! against an agent that serves `/minicap`. For a recording that works today,
//! prefer [`start_recording`](Device::start_recording), which drives the device's
//! own `screenrecord` via `adbutils`.
//!
//! Requires the `screenrecord` feature.

use std::path::Path;

use adbutils::screenrecord::ScreenRecorder;
use futures_core::Stream;

use crate::device::Device;
use crate::errors::{Error, Result};

impl Device {
    /// Start a native screen recording to `filename` (device `screenrecord` →
    /// mp4, 3-minute cap). Returns a handle; call `stop()` to finalize.
    pub async fn start_recording(&self, filename: impl AsRef<Path>) -> Result<ScreenRecorder> {
        Ok(self.adb().start_recording(filename).await?)
    }

    /// Stream raw minicap JPEG frames (`_iter_minicap`). Best-effort: requires an
    /// agent that serves the `/minicap` WebSocket. Each item is one JPEG frame.
    pub async fn minicap_frames(&self, port: u16) -> Result<impl Stream<Item = Result<Vec<u8>>>> {
        use adbutils::proto::Network;
        use tokio_tungstenite::client_async;
        use tokio_tungstenite::tungstenite::protocol::Message;

        // WebSocket over the raw adb device socket to /minicap.
        let sock = self
            .adb()
            .create_connection(Network::Tcp, &port.to_string())
            .await?;
        let url = format!("ws://127.0.0.1:{port}/minicap");
        let (ws, _resp) = client_async(&url, sock)
            .await
            .map_err(|e| Error::Http(format!("minicap ws handshake failed: {e}")))?;

        Ok(async_stream::try_stream! {
            use futures_util::StreamExt;
            let mut ws = ws;
            while let Some(msg) = ws.next().await {
                let msg = msg.map_err(|e| Error::Http(format!("minicap ws error: {e}")))?;
                match msg {
                    Message::Binary(data) => yield data.to_vec(),
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        })
    }
}
