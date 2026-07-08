# uiautomator2 (Rust)

Async Rust client for [uiautomator2](https://github.com/openatx/uiautomator2)
Android UI automation. A port of the Python library, built on the
[`adbutils`](../adbutils-rust) crate.

Talks to an on-device HTTP/JSON-RPC server (`u2.jar`, launched via `app_process`)
over a raw adb `tcp:` socket — no host-side port forward.

## Usage

```rust
#[tokio::main]
async fn main() -> uiautomator2::Result<()> {
    let d = uiautomator2::connect(None).await?;      // sole connected device
    println!("{:?}", d.info().await?);               // deviceInfo

    d.find(uiautomator2::Selector::new().text("OK")).click(None).await?;
    d.xpath("//android.widget.Button").click(10.0).await?;
    d.swipe_ext(uiautomator2::Direction::Up, 0.8, None).await?;
    Ok(())
}
```

## What's implemented

- **Transport / server** (`jsonrpc`, `server`): HTTP/1.1 over the adb socket,
  JSON-RPC (`POST /jsonrpc/0`) with the same error dispatch as Python, MD5-gated
  `u2.jar` push + `app_process` launch, `/ping` readiness, stop→start→retry recovery.
- **Device** (`device`): `deviceInfo`, `window_size`, `click`/`double_click`/
  `long_click`/`swipe`/`swipe_points`/`drag`/`press`/`keyevent`, `screenshot`
  (base64 JPEG + adb fallback), `dump_hierarchy`, `screen_on/off`,
  orientation/freeze, clipboard, notifications, `app_*` (via adbutils). Fractional
  coords (`< 1.0`) are screen fractions.
- **Selector / UiObject** (`selector`, `uiobject`): `d.find(Selector::new().text(...))`
  → `exists`/`info`/`count`/`bounds`/`center`, `click`/`long_click`/`set_text`/
  `get_text`, `wait`/`wait_gone`, `child`/`sibling`/`get(index)`, `scroll_*`/`fling_*`.
- **Session** (`session`): app-scoped handle with pid-change detection.
- **XPath** (`xpath`, feature): pure-Rust — the u2 DSL (`@id`, `%text%`, `^regex`,
  plain) expanded onto `sxd-xpath`, with a `regex` post-filter for EXSLT `re:match`,
  and `<node class=…>` rewritten to element tags so `//android.widget.Button` works.
- **Watcher** (`watcher`, feature): background polling with typed actions
  (click/press/callback), `WatchContext`-style `wait_stable`.
- **Swipe / Settings** (`swipe`, `settings`): directional gestures; runtime config.
- **IME** (`input`, feature): installs the AdbKeyboard APK and drives it with
  `am broadcast` (base64 text).
- **Image** (`image`, feature): template matching via `imageproc`
  (`image_match`/`image_wait`/`image_click`).
- **Screen recording** (`screenrecord`, feature): native device `screenrecord` →
  mp4 (via adbutils), plus a best-effort minicap WebSocket frame client.
- **Ext** (`ext`, feature): `perf` (memory PSS + CPU%), `info` (device/app
  metadata), `htmlreport` (explicit annotated-screenshot recorder).

## Features

`default = ["xpath", "input"]`. Optional: `image`, `screenrecord`, `ext`, and
`e2e` (device tests). Enable everything with `--all-features`.

## Assets

`u2.jar` (v0.4.0) and `app-uiautomator.apk` (v2.4.0) are vendored under `assets/`
and embedded via `include_bytes!`. `build.rs` re-fetches them if missing.

## Testing

Unit tests run without a device (JSON-RPC envelope + error dispatch, Selector JSON
shape, xpath DSL + class-tag rewrite + regex post-filter, image matching).

```
cargo test
cargo clippy --all-features --all-targets
```

End-to-end tests (`e2e` feature) drive a real device: they provision `u2.jar`,
start the server, and exercise deviceInfo, dump_hierarchy, selectors, xpath,
swipe, watcher, IME install, image match, and perf.

```
adb devices
cargo test --features e2e,image,ext,screenrecord -- --test-threads=1
```

## Notes / parity gaps

- Deferred UiObject extras: `child_by_text/description/instance`, spatial
  `left/right/up/down`, and the fluent `scroll()/fling()` builder (direct
  `scroll_*`/`fling_*` methods are present).
- The minicap live-frame path needs the legacy atx-agent (not served by `u2.jar`);
  prefer the native `start_recording`.
- `ext/perf` charts (matplotlib) and the `ext/info` phone-model table are deferred.
- `htmlreport` is an explicit recorder, not a monkeypatch.
