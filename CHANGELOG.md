# Changelog

## Unreleased

Ports `openatx/uiautomator2` `3.15.1–3.17.0` updates and upgrades bundled
`assets/u2.apk` from `0.5.8` to `0.5.12`:

- **Bundled server (`assets/u2.apk` `0.5.12`):**
  - Updated `assets/u2.apk` to release `u2-0.5.12` (SHA-256 verified) and bumped
    `server::U2_APK_VERSION` to `"0.5.12"` (includes Android 17
    `createWindowContext()` fallback / `getDisplayDensity` fix from `0.5.9`,
    topmost-first window dump order with `window-type` and `window-layer`
    attributes from `0.5.11`, and multi-touch W3C `performActions` support
    across displays from `0.5.12`).
- **APK push retry & fallback (`server`, `u2` CLI):**
  - Added `FALLBACK_REMOTE_APK` (`/data/local/tmp/u2dir/u2.apk`) and `parent_dir`
    helper.
  - On device-side push failure (`FAIL` / `Push not complete`), `Server` now
    removes the target and retries once, then falls back to
    `FALLBACK_REMOTE_APK` when using `DEFAULT_REMOTE_APK` (leaving explicit
    `U2_APK_PATH` untouched). Non-push transport errors propagate immediately.
  - `u2 purge` now removes `FALLBACK_REMOTE_APK` and tries `rmdir` on its parent
    directory without `rm -rf`.
- **XPath (`xpath`):**
  - Preserved negative coordinates in `XmlElement::bounds()` (`-?\d+`).
  - Added `XmlElement::offset(px, py)` and `XmlElement::center_offset(offset)`
    with integer truncation matching `UiObject::center`.
- **`app_current` PID parsing (`device`):**
  - Matched `Hist #N: ActivityRecord{<id>...}` entries to the resumed
    `ActivityRecord` ID so another activity in the same package cannot supply
    the PID, while allowing bare `ProcessRecord` lines inside the matched
    `Hist` entry.
- **Scroll HTTP timeout (`uiobject`):**
  - Added `Scroll::http_timeout(Duration)` and `MAX_SCROLL_HTTP_TIMEOUT`
    (`2_147_483.647 s`), validated before RPC dispatch without adding the
    timeout to the selector or RPC params.
- **Interpolated touch moves (`device`, `display`):**
  - Added `Device::touch() -> Touch` (`down`, `move_to`, `move_steps`, `up`,
    `sleep`, `ok`) and `DEFAULT_TOUCH_MOVE_INTERVAL` (`20 ms`) with per-display
    position and rejection tracking shared across `Device` and `Device::display(id)`.
  - Preserved subpixel `f64` coordinates via `abs_pos_f64` / `json_coord` and
    rejected negative/non-finite coordinates.
  - Cleared touch state for a released virtual display in
    `Device::release_virtual_display`.
- **Parity fixes vs upstream Python `3.16.0` (`selector`, `uiobject`, `input`, `device`, docs):**
  - Added `Selector::clear_instance` (recursive); `UiObject::get` now clears
    any existing `instance` before counting and errors on out-of-range negative
    indexes (`#1252`).
  - `Device::set_input_ime(true)` now waits for `AdbKeyboard` registration after
    install and returns early when already active; `ime_send_keys`,
    `ime_clear_text`, and `hide_keyboard` ensure the IME is active first.
  - `Device::send_keys_clipboard` now verifies the clipboard write before
    pasting on display 0 and routes secondary displays through `send_text` /
    `set_text` without touching the global clipboard or IME.
  - `parse_foreground_app` now combines preamble with visible task blocks (and
    excludes hidden tasks) when `topResumedActivity` is printed before tasks.
  - `Device::long_press` / `long_press_code` reject secondary displays instead
    of injecting into global focus.
  - Updated stale `u2.jar` / AdbKeyboard APK references in `README.md`.
- **Secondary-display `child_by_*` guard & string child handles (`selector`, `uiobject`):**
  - Ports `openatx/uiautomator2` `3.16.1` (`#1292`): added
    `Selector::display_id_value`, guarded `UiObject::child_by_text`,
    `child_by_description`, and `child_by_instance` to return
    `Error::RpcInvalid("child_by_* only supports the default display")` before
    dispatching any RPC when the parent selector, child selector, or
    `Device::display_id()` targets a secondary display.
  - Added mock-adb unit tests verifying pre-RPC rejection and opaque string
    child handles across `click`, `long_click`, `swipe_direction`, `screenshot`,
    `gesture`, and `drag_to` on display 0.
- **Multi-touch W3C actions across displays (`device`):**
  - Ports `openatx/uiautomator2` `3.17.0` (`#1291`): added
    `Device::perform_actions`, `Device::perform_multi_pointer_gesture`,
    `Touch::perform_actions`, and `Touch::perform_multi_pointer_gesture`
    dispatching `performActions` with optional `display_id`.
  - Accepts W3C actions arrays, `{"actions": [...]}` objects, and pointer
    trajectory arrays; resolves fractional coordinates (`< 1.0`) against the
    target display size (cached once per call), validates inputs before RPC
    dispatch, pads shorter trajectories with `pause` steps, and appends an
    upgrade hint (`u2 init`) on `-32601` / `Method not found`.
  - Added mock-adb unit tests covering default and secondary displays, all input
    formats, `false` propagation, `-32601` hint, invalid inputs, and legacy
    `injectInputEvent` touch calls.

## 0.2.0

Upgrades the bundled device server/IME and ports `openatx/uiautomator2`
`3.13.0–3.15.0` APIs:

**Unified server & IME (`assets/u2.apk` `0.5.8`):**

- Replaced legacy `assets/u2.jar` (`0.4.0`) and `assets/app-uiautomator.apk`
  (`2.4.0`) with the single unified `assets/u2.apk` (`0.5.8`, shared between
  `server` and `input`).
- Switched `app_process` launch entry point to `com.github.uiautomator2.Console`
  with single-quoted path escaping and `U2_APK_PATH` override support.
- Updated `IME_ID` to `com.github.uiautomator2/.AdbKeyboard` with version check
  and reinstall fallback; added `com.github.uiautomator2` to `OUR_APPS`.

**`3.14.0` fixes:**

- Added `connect_with_timeout`, `connect_usb_with_timeout`,
  `connect_server_with_timeout`, `Device::connect_with_timeout`,
  `Server::connect_with_timeout`, and `Server::start_with_timeout` (keeping
  existing `connect`/`start` signatures with the 30 s default).
- Updated `Device::app_current` to prefer `dumpsys activity activities`, fall
  back to `dumpsys window displays` (Android 15+ removed focus lines from
  `dumpsys window windows`), and finally `adbutils::AdbDevice::app_current`.
- Added `Device::app_current_on_display(display_id)`.

**Display & virtual display APIs (`display`):**

- Added `DisplayImePolicy`, `DisplayInfo`, `VirtualDisplayOptions`,
  `DISPLAY_FLAG_*`, `VIRTUAL_DISPLAY_FLAG_*`, `DEFAULT_VIRTUAL_DISPLAY_FLAGS`,
  and `has_focus_isolation_flags`.
- Added `Device` methods: `displays`, `display(id)` (multi-display scoping
  across gestures, `window_size`, `screenshot`, `dump_hierarchy`, `app_start`,
  `app_current`, `find`, keys, and `send_text`), `send_text`,
  `create_virtual_display`, `resize_virtual_display`,
  `set_virtual_display_rotation`, `release_virtual_display`,
  `set_display_ime_policy`, `get_display_ime_policy`, `get_display_flags`, and
  `is_display_focus_isolated`.
- Added `Selector::display_id` / `has_display_id` (mask `0`, keeping display 0
  payloads byte-identical).

**Helpers, XPath gestures & optional CLI:**

- Added `Device::shell`, `Device::push`, `Device::pull`,
  `Device::screenshot_with_quality` (lossless `GET /screenshot/0` PNG when
  `None`), `Device::dump_hierarchy_ext` (`root_in_active`),
  `Device::long_click_swipe`, `Device::ime_window`,
  `Device::send_keys_clipboard`, `Device::clear_text_focused`, and
  secondary-display `send_action(SmartEnter | Code(0))`.
- Performance: coarse-to-fine pyramid template matching (`src/image.rs`,
  ~21× faster in release: `5.82 s` → `0.27 s` incl. screenshot), faster
  `75 ms` `/ping` poll + `STAT` APK size check + warm `/ping` fast-path
  (`src/server.rs`), and trimmed `image` crate features (`jpeg`, `png`).
- Added `Perf::fps` / `Perf::sample` / `Perf::write_chart_report` /
  `render_svg_chart` (`ext`), `lookup_market_name` + `DeviceInfo::market_name`
  (`ext/info`), `HtmlReport` `steps.json` + status badges + timestamps +
  `record_long_click` (`ext/htmlreport`), `match_in_multiscale` /
  `Device::image_match_multiscale` (`image`), `Watcher::sleep_watch` /
  `XPathSelector::click_watched` (`xpath`), and remote TCP reconnect in
  `Server`.
- Added `XPathSelector::swipe` and `XPathSelector::scroll`.
- Added optional `cli` feature building `u2` (`init`, `purge`, `current`,
  `screenshot`, `shell`, `push`, `pull`, `install`, `uninstall`, `doctor`,
  `version`).

Verified with unit tests (`cargo test --all-features`) and clippy; real-device
e2e verification pending an attached Android device.

## 0.1.2

Closes the remaining API parity gaps with `uiautomator2-python` — thin wrappers
over JSON-RPC / adb shell that were outside the earlier milestone scopes.

**`Device`:**

- **Low-level touch** — `touch_down` / `touch_move` / `touch_up` (`injectInputEvent`).
- **`long_press` / `long_press_code`** — key long-press via `input keyevent --longpress`.
- **`orientation`** getter (derived from `displayRotation`).
- **Toast** — `last_toast`, `clear_toast`, `make_toast` (`make_toast` depends on
  server support; some `u2.jar` builds lack `makeToast`).
- **Traversed text** — `last_traversed_text`, `clear_traversed_text`.
- **App management** — `app_uninstall`, `app_uninstall_all`, `app_list_running`,
  `app_stop_all`, `app_wait`, `wait_activity`.
- **`implicitly_wait`** getter/setter and **`unlock`**.

**IME (`input`):**

- **`send_action`** with an `EditorAction` enum (go/search/send/next/done/previous/
  raw code / smart-enter), driving `ADB_KEYBOARD_EDITOR_CODE` / `ADB_KEYBOARD_SMART_ENTER`.

**`UiObject`:**

- **`pinch_in` / `pinch_out`**, two-finger **`gesture`**, element-relative
  **`swipe_direction`**, bounds-cropped **`screenshot`**, and **`click_gone`**.

Verified on a real device (9 new e2e tests). Still deferred: perf charts, the
ext/info phone-model table, and minicap mp4 muxing.

## 0.1.1

Added the deferred `UiObject` extras (full parity with the Python `_selector.py`):

- **`child_by_text` / `child_by_description` / `child_by_instance`** — server-side
  child searches. These return a server-produced selector, so `UiObject` now holds
  either a locally-built `Selector` or a raw selector value.
- **Spatial neighbors** — `right`/`left`/`up`/`down`, finding the nearest matching
  element by bounds intersection geometry (`__view_beside`).
- **Fluent scroll/fling builders** — `obj.scroll().vert().to_end(max, steps)` and
  `obj.fling().horiz().forward()`, alongside the existing direct
  `scroll_*`/`fling_*` methods.

Verified on a real device (child_by_instance round-trips a raw selector that
resolves; scroll/fling/spatial RPC paths exercised).

## 0.1.0

Initial release. Async Rust port of uiautomator2-python built on `adbutils-rs`.
Transport + server lifecycle, `Device`, `Selector`/`UiObject`, `Session`,
pure-Rust XPath, watcher, swipe, settings, IME, image template matching,
screen recording, and ext (perf/info/htmlreport). 18 unit + 16 real-device e2e
tests.
