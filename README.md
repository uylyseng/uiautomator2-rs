# uiautomator2 (Rust)

Async Rust client for [uiautomator2](https://github.com/openatx/uiautomator2)
Android UI automation. A port of the Python library, built on the
[`adbutils-rs`](https://crates.io/crates/adbutils-rs) crate.

Talks to an on-device HTTP/JSON-RPC server (`u2.apk`, launched via `app_process`
with `com.github.uiautomator2.Console`) over a raw adb `tcp:` socket — no
host-side port forward.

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
  JSON-RPC (`POST /jsonrpc/0`) with the same error dispatch as Python, size/MD5-gated
  `u2.apk` push (`U2_APK_PATH` override, retry + fallback to
  `/data/local/tmp/u2dir/u2.apk`) + `app_process` launch, `/ping` readiness,
  configurable connect timeout, stop→start→retry recovery.
- **Display & virtual displays** (`display`): `Device::display(id)` scoping
  (routes gestures, `window_size`, `screenshot`, `dump_hierarchy`, `app_start`,
  `app_current`, `find`, keys, and `send_text` to the target display),
  `displays`, `create_virtual_display`, `resize_virtual_display`,
  `set_virtual_display_rotation`, `release_virtual_display`,
  `set_display_ime_policy`, `get_display_ime_policy`, `get_display_flags`,
  `is_display_focus_isolated`, `DisplayImePolicy`, `DisplayInfo`,
  `VirtualDisplayOptions`, and `VIRTUAL_DISPLAY_FLAG_*` constants.
- **Device** (`device`): `deviceInfo`, `window_size`, `click`/`double_click`/
  `long_click`/`swipe`/`swipe_points`/`drag`/`press`/`keyevent`, `touch()`
  (`down`/`move_to`/`move_steps`/`up`/`sleep`/`ok`, per-display interpolation,
  `perform_actions`/`perform_multi_pointer_gesture`),
  `perform_actions`/`perform_multi_pointer_gesture` (W3C pointer actions across
  displays),
  `screenshot` (base64 JPEG + lossless `GET /screenshot/0` + adb fallback),
  `dump_hierarchy` (topmost-first windows with `window-type`/`window-layer`),
  `screen_on/off`, orientation/freeze, clipboard, notifications, `app_*` (via
  adbutils). Fractional coords (`< 1.0`) are screen fractions.
- **Selector / UiObject** (`selector`, `uiobject`): `d.find(Selector::new().text(...))`
  → `exists`/`info`/`count`/`bounds`/`center`, `click`/`long_click`/`set_text`/
  `get_text`, `wait`/`wait_gone`, `child`/`sibling`/`get(index)` (negative-index
  bounds check), `scroll_*`/`fling_*`, `Scroll::http_timeout`.
- **Session** (`session`): app-scoped handle with pid-change detection.
- **XPath** (`xpath`, feature): pure-Rust — the u2 DSL (`@id`, `%text%`, `^regex`,
  plain) expanded onto `sxd-xpath`, with a `regex` post-filter for EXSLT `re:match`,
  `<node class=…>` rewritten to element tags so `//android.widget.Button` works,
  negative bounds preserved, and `XmlElement::offset` / `center_offset`.
- **Watcher** (`watcher`, feature): background polling with typed actions
  (click/press/callback), `WatchContext`-style `wait_stable`.
- **Swipe / Settings** (`swipe`, `settings`): directional gestures; runtime config.
- **IME** (`input`, feature): installs the bundled `com.github.uiautomator2/.AdbKeyboard`
  IME from `u2.apk` and drives it with `am broadcast` (base64 text), plus
  clipboard-verified `send_keys_clipboard` (safe on secondary displays).
- **Image** (`image`, feature): template matching via `imageproc`
  (`image_match`/`image_wait`/`image_click`).
- **Screen recording** (`screenrecord`, feature): native device `screenrecord` →
  mp4 (via adbutils), plus a best-effort minicap WebSocket frame client.
- **Ext** (`ext`, feature): `perf` (memory PSS + CPU%), `info` (device/app
  metadata), `htmlreport` (explicit annotated-screenshot recorder).

## Features

`default = ["xpath", "input"]`. Optional: `image`, `screenrecord`, `ext`,
`cli` (builds the `u2` binary with `init`/`purge`/`current`/`screenshot`/`shell`/`push`/`pull`/`install`/`uninstall`/`doctor`/`version`),
and `e2e` (device tests). Enable everything with `--all-features`.

## Assets

The unified `u2.apk` (v0.5.12, matching `openatx/uiautomator2` `3.17.0` /
tag `u2-0.5.12`) is vendored under `assets/` and embedded once via
`include_bytes!` for both the JSON-RPC server (`server`) and the bundled
`com.github.uiautomator2/.AdbKeyboard` IME (`input`). Set `U2_APK_PATH` at
runtime to override the default on-device path (`/data/local/tmp/u2.apk`).

## Testing

Unit tests run without a device (JSON-RPC envelope + error dispatch, Selector JSON
shape, xpath DSL + class-tag rewrite + regex post-filter, image matching).

```
cargo test
cargo clippy --all-features --all-targets
```

End-to-end tests (`e2e` feature) drive a real device: they provision `u2.apk`,
start the server, and exercise deviceInfo, dump_hierarchy, selectors, xpath,
swipe, watcher, IME install, image match, and perf.

```
adb devices
cargo test --features e2e,image,ext,screenrecord -- --test-threads=1
```

## Notes / parity gaps

- Some Python convenience APIs remain outside the Rust surface; see the changelog
  for implemented parity additions and remaining feature-specific limitations.
- The minicap live-frame path needs the legacy atx-agent (not served by `u2.apk`);
  prefer the native `start_recording`.
- `ext/perf` renders pure-Rust SVG/HTML charts (no matplotlib needed),
  `ext/info` includes a compact model marketing-name lookup table, and
  `htmlreport` exports `index.html` + `steps.json` as an explicit recorder.
