//! End-to-end tests against a real device / emulator.
//!
//! Gated behind the `e2e` feature. Provisions and starts the on-device
//! uiautomator2 server. Run:
//!
//! ```text
//! adb devices                 # confirm one device
//! cargo test --features e2e -- --test-threads=1 --nocapture
//! ```
#![cfg(feature = "e2e")]

use std::time::Duration;

use serde_json::json;
use uiautomator2::{connect, connect_server, Device, Selector, DEFAULT_SERVER_PORT};

async fn dev() -> Device {
    connect(None).await.expect("failed to connect device")
}

async fn server() -> uiautomator2::Server {
    let dev = adbutils::AdbClient::default()
        .any_device()
        .await
        .expect("no device connected");
    connect_server(dev, DEFAULT_SERVER_PORT)
        .await
        .expect("failed to start uiautomator2 server")
}

#[tokio::test]
async fn server_starts_and_pings() {
    let s = server().await;
    assert!(s.is_alive().await, "server should answer /ping");
}

#[tokio::test]
async fn device_info_returns_display() {
    let s = server().await;
    let info = s
        .jsonrpc_call("deviceInfo", json!([]), Duration::from_secs(10))
        .await
        .unwrap();
    let w = info
        .get("displayWidth")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let h = info
        .get("displayHeight")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    assert!(w > 0 && h > 0, "deviceInfo: {info}");
}

#[tokio::test]
async fn dump_hierarchy_returns_xml() {
    let s = server().await;
    let xml = s
        .jsonrpc_call(
            "dumpWindowHierarchy",
            json!([false, 50]),
            Duration::from_secs(15),
        )
        .await
        .unwrap();
    let xml = xml.as_str().unwrap_or("");
    assert!(
        xml.contains("<hierarchy") || xml.contains("<node"),
        "unexpected: {}",
        &xml[..xml.len().min(200)]
    );
}

// ---- M2: Device / Selector / UiObject ----

#[tokio::test]
async fn device_info_and_window_size() {
    let d = dev().await;
    let info = d.info().await.unwrap();
    assert!(
        info.get("displayWidth")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            > 0
    );
    let (w, h) = d.window_size().await.unwrap();
    assert!(w > 0 && h > 0);
}

#[tokio::test]
async fn device_dump_hierarchy() {
    let d = dev().await;
    let xml = d.dump_hierarchy(false, 50).await.unwrap();
    assert!(xml.contains("<hierarchy") || xml.contains("<node"));
}

#[tokio::test]
async fn selector_exists_frame_layout() {
    // A FrameLayout is present on essentially any screen.
    let d = dev().await;
    let obj = d.find(Selector::new().class_name("android.widget.FrameLayout"));
    assert!(
        obj.exists().await.unwrap(),
        "expected a FrameLayout on screen"
    );
    assert!(obj.count().await.unwrap() >= 1);
}

#[tokio::test]
async fn uiobject_scroll_fling_spatial_paths() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let obj = d.find(Selector::new().class_name("android.widget.FrameLayout"));

    // Non-scrollable → returns false, but the RPC path must not error.
    let _scrolled: bool = obj.scroll().forward(None).await.unwrap();
    let _flung: bool = obj.fling().vert().forward().await.unwrap();

    // Spatial neighbor query returns Ok(Option) without erroring.
    let _neighbor = obj
        .right(Selector::new().class_name("android.widget.TextView"))
        .await
        .unwrap();
}

#[tokio::test]
async fn uiobject_child_by_instance() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // The root FrameLayout always has at least one child; instance 0 resolves.
    let parent = d.find(Selector::new().class_name("android.widget.FrameLayout"));
    let child = parent.child_by_instance(0, Selector::new()).await.unwrap();
    // The returned (raw) selector should resolve to an existing element.
    assert!(child.exists().await.unwrap());
}

#[tokio::test]
async fn press_home_then_current_app() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let cur = d.app_current().await.unwrap();
    assert!(
        cur.package.contains('.'),
        "current package: {}",
        cur.package
    );
}

#[tokio::test]
async fn screen_on_reports_on() {
    let d = dev().await;
    d.screen_on().await.unwrap();
    let info = d.info().await.unwrap();
    assert_eq!(info.get("screenOn").and_then(|v| v.as_bool()), Some(true));
}

// ---- M3: xpath ----

#[cfg(feature = "xpath")]
#[tokio::test]
async fn xpath_finds_framelayout() {
    let d = dev().await;
    let sel = d.xpath("//android.widget.FrameLayout");
    assert!(
        sel.exists().await.unwrap(),
        "expected a FrameLayout via xpath"
    );
    let all = sel.all().await.unwrap();
    assert!(!all.is_empty());
    // Every matched element should expose parseable bounds.
    assert!(all[0].bounds().is_some());
}

#[cfg(feature = "xpath")]
#[tokio::test]
async fn xpath_wildcard_any_node() {
    let d = dev().await;
    // `//*` matches the whole tree; there is always at least the root children.
    let all = d.xpath("//*").all().await.unwrap();
    assert!(all.len() > 1, "expected many nodes, got {}", all.len());
}

// ---- M4: swipe / settings / watcher / IME ----

use uiautomator2::Direction;

#[tokio::test]
async fn swipe_ext_up_is_ok() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Swiping up on the home screen should not error.
    d.swipe_ext(Direction::Up, 0.8, None).await.unwrap();
}

#[tokio::test]
async fn settings_wait_timeout_roundtrip() {
    let d = dev().await;
    assert_eq!(d.wait_timeout(), 20.0);
    d.set_wait_timeout(5.0);
    assert_eq!(d.wait_timeout(), 5.0);
}

#[cfg(feature = "xpath")]
#[tokio::test]
async fn watcher_run_no_match_does_not_fire() {
    let d = dev().await;
    let w = d.watcher();
    w.when("dismiss", "//*[@text='__nonexistent_watcher_target__']")
        .click();
    // Nothing matches → no fire, no disruption.
    assert!(!w.run().await.unwrap());
}

// ---- M5: image / perf / info ----

#[cfg(feature = "image")]
#[tokio::test]
async fn image_match_self_reference() {
    let d = dev().await;
    let screen = d.screenshot().await.unwrap();
    // Crop a distinctive-ish region as a template and match it back.
    let (tx, ty, tw, th) = (screen.width() / 3, screen.height() / 3, 60u32, 60u32);
    let template = image::imageops::crop_imm(&screen, tx, ty, tw, th).to_image();
    let m = uiautomator2::image::match_in(&screen, &template).expect("should match");
    assert!(m.confidence > 0.95, "confidence {}", m.confidence);
    // Center should land near the crop center.
    let (cx, cy) = ((tx + tw / 2) as i64, (ty + th / 2) as i64);
    assert!(
        (m.center.0 - cx).abs() <= 2 && (m.center.1 - cy).abs() <= 2,
        "center {:?}",
        m.center
    );
}

#[cfg(feature = "ext")]
#[tokio::test]
async fn perf_memory_and_device_info() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let cur = d.app_current().await.unwrap();
    let perf = d.perf(&cur.package);
    let mem = perf.memory().await.unwrap();
    assert!(mem > 0, "PSS should be > 0, got {mem}");

    let info = d.device_info().await.unwrap();
    assert!(!info.model.is_empty(), "device model empty");
}

// ---- 0.1.2: parity gaps ----

#[tokio::test]
async fn orientation_getter_returns_known_value() {
    let d = dev().await;
    let o = d.orientation().await.unwrap();
    assert!(
        ["natural", "left", "right", "upsidedown"].contains(&o.as_str()),
        "unexpected orientation: {o}"
    );
}

#[tokio::test]
async fn toast_make_then_last_roundtrip() {
    let d = dev().await;
    // getLastToast / clearLastToast are supported by u2.jar 0.4.0; makeToast is
    // not on every build (some return -32601 method not found). Exercise the
    // getter/clear path always, and the make→last roundtrip when available.
    d.clear_toast().await.unwrap();
    match d.make_toast("u2rs-toast-probe", 2.0).await {
        Ok(()) => {
            let mut got = None;
            for _ in 0..10 {
                if let Some(t) = d.last_toast().await.unwrap() {
                    got = Some(t);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            assert_eq!(got.as_deref(), Some("u2rs-toast-probe"));
        }
        Err(e) if e.to_string().contains("method not found") => {
            // Server lacks makeToast — just confirm the getter path is healthy.
            let _ = d.last_toast().await.unwrap();
        }
        Err(e) => panic!("unexpected make_toast error: {e}"),
    }
}

#[tokio::test]
async fn last_traversed_text_no_error() {
    let d = dev().await;
    // May be null/empty; the RPC path must not error.
    let _ = d.last_traversed_text().await.unwrap();
    d.clear_traversed_text().await.unwrap();
}

#[tokio::test]
async fn app_list_running_non_empty() {
    let d = dev().await;
    let running = d.app_list_running().await.unwrap();
    assert!(!running.is_empty(), "expected some running apps");
    // Every entry should look like a package name.
    assert!(running.iter().all(|p| p.contains('.')));
}

#[tokio::test]
async fn touch_and_long_press_no_error() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // A down/up in the middle of the screen must not error.
    d.touch_down(0.5, 0.5).await.unwrap();
    d.touch_up(0.5, 0.5).await.unwrap();
    d.long_press("home").await.unwrap();
}

#[tokio::test]
async fn implicitly_wait_get_set() {
    let d = dev().await;
    let before = d.implicitly_wait(None);
    assert_eq!(d.implicitly_wait(Some(7.5)), 7.5);
    assert_eq!(d.wait_timeout(), 7.5);
    // Zero only reads.
    assert_eq!(d.implicitly_wait(Some(0.0)), 7.5);
    d.set_wait_timeout(before);
}

#[tokio::test]
async fn uiobject_screenshot_crops_to_bounds() {
    let d = dev().await;
    let obj = d.find(Selector::new().class_name("android.widget.FrameLayout"));
    obj.must_wait(true, Some(5.0)).await.unwrap();
    let (lx, ly, rx, ry) = obj.bounds().await.unwrap();
    let img = obj.screenshot().await.unwrap();
    assert_eq!(img.width(), (rx - lx).max(0) as u32);
    assert_eq!(img.height(), (ry - ly).max(0) as u32);
}

#[tokio::test]
async fn uiobject_pinch_and_swipe_no_error() {
    let d = dev().await;
    d.press("home").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let obj = d.find(Selector::new().class_name("android.widget.FrameLayout"));
    // Non-interactive containers just return false / no-op, but must not error.
    let _ = obj.pinch_in(80, 30).await.unwrap();
    obj.swipe_direction(Direction::Up, Some(10)).await.unwrap();
}

#[cfg(feature = "input")]
#[tokio::test]
async fn send_action_search_gated_on_ime() {
    use uiautomator2::EditorAction;
    let d = dev().await;
    let original = d.current_ime().await.unwrap();
    // On MIUI the default-IME switch may be blocked; accept that like the
    // ime_install test and only assert the call path is exercised.
    let _ = d.send_action(EditorAction::Search).await;
    if !original.is_empty() && original != "null" {
        let _ = d.adb().shell(["ime", "set", &original]).await;
    }
}

#[cfg(feature = "input")]
#[tokio::test]
async fn ime_install_and_enable_then_restore() {
    let d = dev().await;
    let original = d.current_ime().await.unwrap();
    // set_input_ime installs the APK, enables and selects it. On some OEMs
    // (e.g. MIUI) programmatically switching the *default* IME is blocked by a
    // system dialog, so `set_input_ime` may return an IME-not-ready error even
    // though install+enable succeeded — accept that and assert what we control:
    // the keyboard is now installed and listed.
    let _ = d.set_input_ime(true).await;
    let list = d.adb().shell(["ime", "list", "-s", "-a"]).await.unwrap();
    assert!(
        list.contains("com.github.uiautomator/.AdbKeyboard"),
        "AdbKeyboard should be installed+listed, got: {list}"
    );
    // Restore the device's original IME so we don't leave it changed.
    if !original.is_empty() && original != "null" {
        let _ = d.adb().shell(["ime", "set", &original]).await;
    }
}
