# Changelog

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
