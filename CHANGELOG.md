# Changelog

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
