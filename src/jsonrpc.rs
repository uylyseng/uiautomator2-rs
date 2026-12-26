//! JSON-RPC transport. Port of `core.py` `_http_request` / `_jsonrpc_call`.
//!
//! HTTP/1.1 is spoken by hand over the raw `TcpStream` returned by
//! `adbutils::AdbDevice::create_connection(Network::Tcp, port)` — the same
//! device-side socket the Python `AdbHTTPConnection` uses. No host-side forward.

use std::time::Duration;

use adbutils::proto::Network;
use adbutils::AdbDevice;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::errors::{Error, Result};

/// A parsed HTTP response.
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Body decoded lossily as UTF-8.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Parse the body as JSON.
    pub fn json(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&self.body)?)
    }
}

/// Send one HTTP request to the device server over a fresh adb socket.
///
/// Mirrors `_http_request`: `User-Agent: uiautomator2`, empty `Accept-Encoding`
/// (nanohttpd gzip leaks), `Content-Type: application/json`. `Connection: close`
/// so the body can be read to EOF.
pub async fn http_request(
    dev: &AdbDevice,
    port: u16,
    method: &str,
    path: &str,
    data: Option<&Value>,
    timeout: Duration,
) -> Result<HttpResponse> {
    let fut = http_request_inner(dev, port, method, path, data);
    match tokio::time::timeout(timeout, fut).await {
        Err(_) => Err(Error::HttpTimeout(format!("{method} {path}"))),
        Ok(r) => r,
    }
}

async fn http_request_inner(
    dev: &AdbDevice,
    port: u16,
    method: &str,
    path: &str,
    data: Option<&Value>,
) -> Result<HttpResponse> {
    let mut sock = dev
        .create_connection(Network::Tcp, &port.to_string())
        .await
        .map_err(|e| Error::Http(format!("unable to connect to uiautomator2 server: {e}")))?;

    let body = data.map(serde_json::to_vec).transpose()?;
    let body_len = body.as_ref().map_or(0, Vec::len);
    let mut req = Vec::with_capacity(192 + body_len);
    use std::io::Write as _;
    let _ = write!(
        req,
        "{method} {path} HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         User-Agent: uiautomator2\r\n\
         Accept-Encoding: \r\n\
         Content-Type: application/json\r\n\
         Connection: close\r\n\
         Content-Length: {body_len}\r\n\r\n"
    );
    if let Some(b) = &body {
        req.extend_from_slice(b);
    }

    sock.write_all(&req).await?;
    sock.flush().await?;

    // Read the full response (server closes on Connection: close).
    let mut raw = Vec::new();
    sock.read_to_end(&mut raw).await?;

    parse_response(raw)
}

/// Parse a raw HTTP/1.1 response into status + body without copying the payload.
fn parse_response(mut raw: Vec<u8>) -> Result<HttpResponse> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| Error::Http("malformed HTTP response (no header terminator)".into()))?;
    let (status, content_len) = {
        let head_str = String::from_utf8_lossy(&raw[..split]);
        let mut lines = head_str.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        // "HTTP/1.1 200 OK"
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Error::Http(format!("bad status line: {status_line:?}")))?;

        let mut content_len = None;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_len = v.trim().parse::<usize>().ok();
                }
            }
        }
        (status, content_len)
    };

    if status != 200 {
        return Err(Error::Http(format!("HTTP request failed: {status}")));
    }
    raw.drain(..split + 4);
    if let Some(n) = content_len {
        raw.truncate(n);
    }
    Ok(HttpResponse { status, body: raw })
}

/// Perform a JSON-RPC call. Mirrors `_jsonrpc_call`: fixed `id=1`, endpoint
/// `POST /jsonrpc/0`, error dispatch by substring.
pub async fn jsonrpc_call(
    dev: &AdbDevice,
    port: u16,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let resp = http_request(dev, port, "POST", "/jsonrpc/0", Some(&payload), timeout).await?;
    let data = resp.json()?;
    if data.get("error").is_some() {
        let text = resp.text();
        dispatch_jsonrpc(&data, &text)
    } else {
        dispatch_jsonrpc(&data, "")
    }
}

/// Turn a parsed JSON-RPC response into a result or a mapped error. Pure — split
/// out so the error dispatch is unit-testable without a device. Mirrors the
/// substring dispatch in `_jsonrpc_call` (`core.py:182-206`).
pub fn dispatch_jsonrpc(data: &Value, text: &str) -> Result<Value> {
    let obj = data
        .as_object()
        .ok_or_else(|| Error::RpcInvalid("Unknown RPC error: not a dict".into()))?;

    if let Some(err) = obj.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let data_field = err.get("data").and_then(Value::as_str).map(str::to_string);

        if text.contains("UiAutomation not connected") {
            return Err(Error::UiAutomationNotConnected(
                "UiAutomation not connected".into(),
            ));
        }
        if message.contains("android.os.DeadObjectException") {
            return Err(Error::UiAutomationNotConnected(
                "android.os.DeadObjectException".into(),
            ));
        }
        if message.contains("android.os.DeadSystemRuntimeException") {
            return Err(Error::UiAutomationNotConnected(
                "android.os.DeadSystemRuntimeException".into(),
            ));
        }
        if message.contains("uiautomator.UiObjectNotFoundException") {
            return Err(Error::UiObjectNotFound(message));
        }
        if message.contains("java.lang.StackOverflowError") {
            return Err(Error::RpcStackOverflow(message));
        }
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
        return Err(Error::RpcUnknown {
            message: format!("Unknown RPC error: {code} {message}"),
            data: data_field,
        });
    }

    obj.get("result")
        .cloned()
        .ok_or_else(|| Error::RpcInvalid("Unknown RPC error: no result field".into()))
}

/// Health check: `GET /ping` returns body `pong`. Mirrors `_check_alive`.
pub async fn ping(dev: &AdbDevice, port: u16) -> bool {
    match http_request(dev, port, "GET", "/ping", None, Duration::from_secs(5)).await {
        Ok(r) => r.body == b"pong",
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_response_with_content_length() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: application/json\r\n\r\nhello-extra-ignored".to_vec();
        let r = parse_response(raw).unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"hello");
    }

    #[test]
    fn parse_response_non_200_errors() {
        let raw = b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 3\r\n\r\nbad".to_vec();
        assert!(parse_response(raw).is_err());
    }

    #[test]
    fn dispatch_returns_result() {
        let data = json!({"jsonrpc":"2.0","id":1,"result":{"ok":true}});
        let v = dispatch_jsonrpc(&data, &data.to_string()).unwrap();
        assert_eq!(v, json!({"ok": true}));
    }

    #[test]
    fn dispatch_maps_uiobject_not_found() {
        let data = json!({"error":{"code":-32002,"message":"...uiautomator.UiObjectNotFoundException..."}});
        let err = dispatch_jsonrpc(&data, &data.to_string()).unwrap_err();
        assert!(matches!(err, Error::UiObjectNotFound(_)));
    }

    #[test]
    fn dispatch_maps_uiautomation_not_connected_from_text() {
        let data = json!({"error":{"code":-1,"message":"boom"}});
        let text = r#"{"error":{"message":"UiAutomation not connected"}}"#;
        let err = dispatch_jsonrpc(&data, text).unwrap_err();
        assert!(matches!(err, Error::UiAutomationNotConnected(_)));
    }

    #[test]
    fn dispatch_missing_result_is_invalid() {
        let data = json!({"jsonrpc":"2.0","id":1});
        assert!(matches!(
            dispatch_jsonrpc(&data, &data.to_string()),
            Err(Error::RpcInvalid(_))
        ));
    }
}
