//! `UiObject` — a lazily-resolved UI element query. Port of the `UiObject` class
//! in `uiautomator2/_selector.py`. Nearly every RPC takes the serialized selector
//! as its first parameter.

use std::time::Duration;

use serde_json::{json, Value};

use crate::device::Device;
use crate::errors::{Error, Result};
use crate::proto::{Direction, SCROLL_STEPS, STEPS_PER_SEC};
use crate::selector::Selector;

/// A UiObject's selector: either a locally-built [`Selector`] or a raw selector
/// value returned by the server (from `child_by_*`). Raw selectors cannot be
/// further structurally narrowed (matching the Python `IndexError`).
#[derive(Clone)]
enum SelectorRef {
    Built(Selector),
    Raw(Value),
}

impl SelectorRef {
    fn to_value(&self) -> Value {
        match self {
            SelectorRef::Built(s) => s.to_value(),
            SelectorRef::Raw(v) => v.clone(),
        }
    }

    /// The explicit integer `displayId` on this selector, if any.
    /// Legacy `childBy*` RPCs return an opaque string handle bound to the
    /// default display, so string selectors return `None`.
    #[cfg_attr(not(test), allow(dead_code))]
    fn display_id(&self) -> Option<i64> {
        match self {
            SelectorRef::Built(s) => s.display_id_value(),
            SelectorRef::Raw(Value::Object(m)) => m.get("displayId").and_then(Value::as_i64),
            SelectorRef::Raw(_) => None,
        }
    }

    /// True when this selector specifies a non-zero (or unexpected truthy)
    /// `displayId`. Legacy opaque string handles always return `false`.
    fn has_secondary_display_id(&self) -> bool {
        match self {
            SelectorRef::Built(s) => s.display_id_value().is_some_and(|id| id != 0),
            SelectorRef::Raw(Value::Object(m)) => {
                m.get("displayId").is_some_and(is_secondary_display_value)
            }
            SelectorRef::Raw(_) => false,
        }
    }
}

fn is_secondary_display_value(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| n.as_f64().is_some_and(|f| f != 0.0), |i| i != 0),
        Value::Bool(true) => true,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A selector bound to a device. Cheap to clone.
#[derive(Clone)]
pub struct UiObject {
    device: Device,
    selector: SelectorRef,
}

impl UiObject {
    pub(crate) fn new(device: Device, selector: Selector) -> Self {
        Self {
            device,
            selector: SelectorRef::Built(selector),
        }
    }

    fn from_raw(device: Device, value: Value) -> Self {
        Self {
            device,
            selector: SelectorRef::Raw(value),
        }
    }

    fn sel(&self) -> Value {
        self.selector.to_value()
    }

    /// The built selector, if this object was not produced by `child_by_*`.
    fn built(&self) -> Option<&Selector> {
        match &self.selector {
            SelectorRef::Built(s) => Some(s),
            SelectorRef::Raw(_) => None,
        }
    }

    async fn rpc(&self, method: &str, mut extra: Vec<Value>) -> Result<Value> {
        let mut params = vec![self.sel()];
        params.append(&mut extra);
        self.device.jsonrpc(method, Value::Array(params)).await
    }

    async fn rpc_with_timeout(
        &self,
        method: &str,
        mut extra: Vec<Value>,
        http_timeout: Option<Duration>,
    ) -> Result<Value> {
        let mut params = vec![self.sel()];
        params.append(&mut extra);
        match http_timeout {
            Some(t) => {
                let t = validate_scroll_http_timeout(t)?;
                self.device
                    .jsonrpc_timeout(method, Value::Array(params), t)
                    .await
            }
            None => self.device.jsonrpc(method, Value::Array(params)).await,
        }
    }

    // ---- query ---------------------------------------------------------------

    /// Whether at least one matching element exists (`exist`).
    pub async fn exists(&self) -> Result<bool> {
        Ok(self.rpc("exist", vec![]).await?.as_bool().unwrap_or(false))
    }

    /// Info dict of the first match (`objInfo`).
    pub async fn info(&self) -> Result<Value> {
        self.rpc("objInfo", vec![]).await
    }

    /// Info dicts of all matching instances (`objInfoOfAllInstances`).
    pub async fn info_all(&self) -> Result<Vec<Value>> {
        Ok(self
            .rpc("objInfoOfAllInstances", vec![])
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    /// Number of matching instances (`count`).
    pub async fn count(&self) -> Result<i64> {
        Ok(self.rpc("count", vec![]).await?.as_i64().unwrap_or(0))
    }

    /// Bounds `(left, top, right, bottom)` from `visibleBounds`/`bounds`.
    pub async fn bounds(&self) -> Result<(i64, i64, i64, i64)> {
        let info = self.info().await?;
        let b = info
            .get("visibleBounds")
            .or_else(|| info.get("bounds"))
            .ok_or_else(|| Error::UiObjectNotFound("no bounds in objInfo".into()))?;
        Ok(bounds_of(b))
    }

    /// Center point, offset a fraction into the bounds (default 0.5, 0.5).
    pub async fn center(&self, offset: Option<(f64, f64)>) -> Result<(i64, i64)> {
        let (lx, ly, rx, ry) = self.bounds().await?;
        let (ox, oy) = offset.unwrap_or((0.5, 0.5));
        let x = lx + ((rx - lx) as f64 * ox) as i64;
        let y = ly + ((ry - ly) as f64 * oy) as i64;
        Ok((x, y))
    }

    // ---- wait ----------------------------------------------------------------

    /// Wait until the element exists (or is gone if `exists=false`)
    /// (`waitForExists`/`waitUntilGone`). `http_timeout = timeout + 10`.
    pub async fn wait(&self, exists: bool, timeout: Option<f64>) -> Result<bool> {
        let t = timeout.unwrap_or_else(|| self.device.wait_timeout());
        let ms = (t * 1000.0) as i64;
        let http_timeout = Duration::from_secs_f64(t + 10.0);
        let method = if exists {
            "waitForExists"
        } else {
            "waitUntilGone"
        };
        let params = json!([self.sel(), ms]);
        Ok(self
            .device
            .jsonrpc_timeout(method, params, http_timeout)
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Wait until the element disappears (`wait_gone`).
    pub async fn wait_gone(&self, timeout: Option<f64>) -> Result<bool> {
        self.wait(false, timeout).await
    }

    /// Wait for existence, erroring if not found (`must_wait`).
    pub async fn must_wait(&self, exists: bool, timeout: Option<f64>) -> Result<()> {
        if self.wait(exists, timeout).await? {
            Ok(())
        } else {
            Err(Error::UiObjectNotFound(format!("{:?}", self.sel())))
        }
    }

    // ---- actions -------------------------------------------------------------

    /// Wait then tap the element center (`click`).
    pub async fn click(&self, timeout: Option<f64>) -> Result<()> {
        self.must_wait(true, timeout).await?;
        let (x, y) = self.center(None).await?;
        self.device.click(x as f64, y as f64).await
    }

    /// Tap only if present within `timeout` (`click_exists`).
    /// When `timeout <= 0`, skips the redundant `waitForExists` RPC and reads `objInfo` directly.
    pub async fn click_exists(&self, timeout: Option<f64>) -> Result<bool> {
        let t = timeout.unwrap_or(0.0);
        if t <= 0.0 {
            let info = match self.info().await {
                Ok(v) => v,
                Err(Error::UiObjectNotFound(_)) => return Ok(false),
                Err(e) => return Err(e),
            };
            let b = info
                .get("visibleBounds")
                .or_else(|| info.get("bounds"))
                .ok_or_else(|| Error::UiObjectNotFound("no bounds in objInfo".into()))?;
            let (lx, ly, rx, ry) = bounds_of(b);
            let (x, y) = (lx + (rx - lx) / 2, ly + (ry - ly) / 2);
            self.device.click(x as f64, y as f64).await?;
            return Ok(true);
        }
        if self.wait(true, Some(t)).await? {
            let (x, y) = self.center(None).await?;
            self.device.click(x as f64, y as f64).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Long-press the element center (`long_click`).
    pub async fn long_click(&self, duration: f64, timeout: Option<f64>) -> Result<()> {
        self.must_wait(true, timeout).await?;
        let (x, y) = self.center(None).await?;
        self.device.long_click(x as f64, y as f64, duration).await
    }

    /// Drag the element onto (x, y) (`dragTo`).
    pub async fn drag_to(&self, x: i64, y: i64, duration: f64) -> Result<()> {
        self.rpc(
            "dragTo",
            vec![json!(x), json!(y), json!((duration * STEPS_PER_SEC) as i64)],
        )
        .await?;
        Ok(())
    }

    // ---- text ----------------------------------------------------------------

    /// Set the element's text; empty clears it (`setText`/`clearTextField`).
    pub async fn set_text(&self, text: &str) -> Result<()> {
        if text.is_empty() {
            self.rpc("clearTextField", vec![]).await?;
        } else {
            self.rpc("setText", vec![json!(text)]).await?;
        }
        Ok(())
    }

    /// Alias for [`set_text`](Self::set_text) (`send_keys`).
    pub async fn send_keys(&self, text: &str) -> Result<()> {
        self.set_text(text).await
    }

    /// Read the element's text (`getText`).
    pub async fn get_text(&self) -> Result<String> {
        Ok(self
            .rpc("getText", vec![])
            .await?
            .as_str()
            .unwrap_or("")
            .to_string())
    }

    /// Clear the element's text (`clearTextField`).
    pub async fn clear_text(&self) -> Result<()> {
        self.rpc("clearTextField", vec![]).await?;
        Ok(())
    }

    // ---- tree navigation -----------------------------------------------------

    /// Narrow to a child matching `sel` (`child`). No-op on raw selectors.
    pub fn child(&self, sel: Selector) -> UiObject {
        match self.built() {
            Some(s) => UiObject::new(self.device.clone(), s.clone().child(sel)),
            None => self.clone(),
        }
    }

    /// Narrow to a sibling matching `sel` (`sibling`). No-op on raw selectors.
    pub fn sibling(&self, sel: Selector) -> UiObject {
        match self.built() {
            Some(s) => UiObject::new(self.device.clone(), s.clone().sibling(sel)),
            None => self.clone(),
        }
    }

    /// Reject `child_by_*` before it can scroll or act on the wrong display.
    fn check_child_display(&self, child: &Selector) -> Result<()> {
        let parent_secondary = self.selector.has_secondary_display_id();
        let child_secondary = child.display_id_value().is_some_and(|id| id != 0);
        if parent_secondary || child_secondary || self.device.display_id() != 0 {
            return Err(Error::RpcInvalid(
                "child_by_* only supports the default display".into(),
            ));
        }
        Ok(())
    }

    /// Find a child by exact text, searching within `child` (`childByText`).
    /// `allow_scroll_search` enables scrolling to find it.
    /// Rejected on secondary displays (matches `openatx/uiautomator2` `3.16.1` / `#1292`).
    pub async fn child_by_text(
        &self,
        txt: &str,
        child: Selector,
        allow_scroll_search: Option<bool>,
    ) -> Result<UiObject> {
        self.check_child_display(&child)?;
        let mut extra = vec![child.to_value(), json!(txt)];
        if let Some(a) = allow_scroll_search {
            extra.push(json!(a));
        }
        let v = self.rpc("childByText", extra).await?;
        Ok(UiObject::from_raw(self.device.clone(), v))
    }

    /// Find a child by exact content-description (`childByDescription`).
    /// Rejected on secondary displays (matches `openatx/uiautomator2` `3.16.1` / `#1292`).
    pub async fn child_by_description(
        &self,
        txt: &str,
        child: Selector,
        allow_scroll_search: Option<bool>,
    ) -> Result<UiObject> {
        self.check_child_display(&child)?;
        let mut extra = vec![child.to_value(), json!(txt)];
        if let Some(a) = allow_scroll_search {
            extra.push(json!(a));
        }
        let v = self.rpc("childByDescription", extra).await?;
        Ok(UiObject::from_raw(self.device.clone(), v))
    }

    /// Find the `inst`-th child matching `child` (`childByInstance`).
    /// Rejected on secondary displays (matches `openatx/uiautomator2` `3.16.1` / `#1292`).
    pub async fn child_by_instance(&self, inst: i64, child: Selector) -> Result<UiObject> {
        self.check_child_display(&child)?;
        let v = self
            .rpc("childByInstance", vec![child.to_value(), json!(inst)])
            .await?;
        Ok(UiObject::from_raw(self.device.clone(), v))
    }

    /// Select a specific instance by index (`__getitem__`). Negative indexes
    /// count from the end after clearing any existing `instance` (matching
    /// upstream `3.11.2` / `#1252`), erroring if out of range.
    pub async fn get(&self, index: i64) -> Result<UiObject> {
        let mut sel = self
            .built()
            .ok_or_else(|| {
                Error::UiObjectNotFound("index unsupported on child_by_* result".into())
            })?
            .clone();
        let idx = if index < 0 {
            sel.clear_instance();
            let count = UiObject::new(self.device.clone(), sel.clone())
                .count()
                .await?;
            resolve_negative_index(index, count)?
        } else {
            index
        };
        sel.update_instance(idx);
        Ok(UiObject::new(self.device.clone(), sel))
    }

    // ---- spatial neighbors ---------------------------------------------------

    /// Nearest matching element to the right (`right`).
    pub async fn right(&self, kwargs: Selector) -> Result<Option<UiObject>> {
        self.view_beside(kwargs, |r1, r2| {
            let (_, t, _, b) = intersect(r1, r2);
            if t < b {
                r2.0 - r1.2
            } else {
                -1
            }
        })
        .await
    }

    /// Nearest matching element to the left (`left`).
    pub async fn left(&self, kwargs: Selector) -> Result<Option<UiObject>> {
        self.view_beside(kwargs, |r1, r2| {
            let (_, t, _, b) = intersect(r1, r2);
            if t < b {
                r1.0 - r2.2
            } else {
                -1
            }
        })
        .await
    }

    /// Nearest matching element above (`up`).
    pub async fn up(&self, kwargs: Selector) -> Result<Option<UiObject>> {
        self.view_beside(kwargs, |r1, r2| {
            let (l, _, r, _) = intersect(r1, r2);
            if l < r {
                r1.1 - r2.3
            } else {
                -1
            }
        })
        .await
    }

    /// Nearest matching element below (`down`).
    pub async fn down(&self, kwargs: Selector) -> Result<Option<UiObject>> {
        self.view_beside(kwargs, |r1, r2| {
            let (l, _, r, _) = intersect(r1, r2);
            if l < r {
                r2.1 - r1.3
            } else {
                -1
            }
        })
        .await
    }

    /// Shared logic for the spatial neighbor searches (`__view_beside`).
    async fn view_beside<F>(&self, kwargs: Selector, dist_fn: F) -> Result<Option<UiObject>>
    where
        F: Fn(Rect, Rect) -> i64,
    {
        let self_rect = self.bounds().await?;
        let candidates = UiObject::new(self.device.clone(), kwargs.clone())
            .info_all()
            .await?;
        let mut min_dist = -1i64;
        let mut found: Option<usize> = None;
        for (index, info) in candidates.iter().enumerate() {
            let Some(b) = info.get("bounds") else {
                continue;
            };
            let dist = dist_fn(self_rect, bounds_of(b));
            if dist >= 0 && (min_dist < 0 || dist < min_dist) {
                min_dist = dist;
                found = Some(index);
            }
        }
        Ok(found.map(|index| {
            let mut sel = kwargs.clone();
            sel.update_instance(index as i64);
            UiObject::new(self.device.clone(), sel)
        }))
    }

    // ---- scroll / fling (direct) --------------------------------------------

    /// Scroll forward (`scrollForward`). `vertical` picks the axis.
    pub async fn scroll_forward(&self, vertical: bool, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .rpc(
                "scrollForward",
                vec![json!(vertical), json!(steps.unwrap_or(SCROLL_STEPS))],
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Scroll backward (`scrollBackward`).
    pub async fn scroll_backward(&self, vertical: bool, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .rpc(
                "scrollBackward",
                vec![json!(vertical), json!(steps.unwrap_or(SCROLL_STEPS))],
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Scroll to the beginning (`scrollToBeginning`).
    pub async fn scroll_to_beginning(
        &self,
        vertical: bool,
        max_swipes: u32,
        steps: Option<u32>,
    ) -> Result<bool> {
        Ok(self
            .rpc(
                "scrollToBeginning",
                vec![
                    json!(vertical),
                    json!(max_swipes),
                    json!(steps.unwrap_or(SCROLL_STEPS)),
                ],
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Scroll to the end (`scrollToEnd`).
    pub async fn scroll_to_end(
        &self,
        vertical: bool,
        max_swipes: u32,
        steps: Option<u32>,
    ) -> Result<bool> {
        Ok(self
            .rpc(
                "scrollToEnd",
                vec![
                    json!(vertical),
                    json!(max_swipes),
                    json!(steps.unwrap_or(SCROLL_STEPS)),
                ],
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Scroll until `target` is visible (`scrollTo`).
    pub async fn scroll_to(&self, target: Selector, vertical: bool) -> Result<bool> {
        Ok(self
            .rpc("scrollTo", vec![target.to_value(), json!(vertical)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Fling forward (`flingForward`).
    pub async fn fling_forward(&self, vertical: bool) -> Result<bool> {
        Ok(self
            .rpc("flingForward", vec![json!(vertical)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Fling backward (`flingBackward`).
    pub async fn fling_backward(&self, vertical: bool) -> Result<bool> {
        Ok(self
            .rpc("flingBackward", vec![json!(vertical)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Fling to the beginning (`flingToBeginning`).
    pub async fn fling_to_beginning(&self, vertical: bool, max_swipes: u32) -> Result<bool> {
        Ok(self
            .rpc("flingToBeginning", vec![json!(vertical), json!(max_swipes)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Fling to the end (`flingToEnd`).
    pub async fn fling_to_end(&self, vertical: bool, max_swipes: u32) -> Result<bool> {
        Ok(self
            .rpc("flingToEnd", vec![json!(vertical), json!(max_swipes)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    // ---- scroll / fling (fluent builders) -----------------------------------

    /// Fluent fling builder (`fling`): `obj.fling().horiz().to_end(500).await`.
    pub fn fling(&self) -> Fling {
        Fling {
            obj: self.clone(),
            vertical: true,
        }
    }

    /// Fluent scroll builder (`scroll`): `obj.scroll().to_end(500, None).await`.
    pub fn scroll(&self) -> Scroll {
        Scroll {
            obj: self.clone(),
            vertical: true,
            http_timeout: None,
        }
    }

    // ---- gestures ------------------------------------------------------------

    /// Pinch in (zoom out) toward the element center by `percent` (`pinch_in`).
    pub async fn pinch_in(&self, percent: i64, steps: i64) -> Result<bool> {
        Ok(self
            .rpc("pinchIn", vec![json!(percent), json!(steps)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Pinch out (zoom in) from the element center by `percent` (`pinch_out`).
    pub async fn pinch_out(&self, percent: i64, steps: i64) -> Result<bool> {
        Ok(self
            .rpc("pinchOut", vec![json!(percent), json!(steps)])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// Two-finger gesture from two start points to two end points (`gesture`).
    /// Coords `< 1.0` are treated as screen fractions.
    pub async fn gesture(
        &self,
        start1: (f64, f64),
        start2: (f64, f64),
        end1: (f64, f64),
        end2: (f64, f64),
        steps: i64,
    ) -> Result<()> {
        let (s1x, s1y) = self.device.abs_pos(start1.0, start1.1).await?;
        let (s2x, s2y) = self.device.abs_pos(start2.0, start2.1).await?;
        let (e1x, e1y) = self.device.abs_pos(end1.0, end1.1).await?;
        let (e2x, e2y) = self.device.abs_pos(end2.0, end2.1).await?;
        self.rpc(
            "gesture",
            vec![
                json!({"x": s1x, "y": s1y}),
                json!({"x": s2x, "y": s2y}),
                json!({"x": e1x, "y": e1y}),
                json!({"x": e2x, "y": e2y}),
                json!(steps),
            ],
        )
        .await?;
        Ok(())
    }

    /// Swipe from the element center toward one of its edges (`swipe`).
    /// `steps` defaults to 10 (~5ms each).
    pub async fn swipe_direction(&self, direction: Direction, steps: Option<u32>) -> Result<()> {
        self.must_wait(true, None).await?;
        let (lx, ly, rx, ry) = self.bounds().await?;
        let cx = (lx + rx) / 2;
        let cy = (ly + ry) / 2;
        // Device::swipe derives steps from duration as `duration * 200`.
        let duration = Some(steps.unwrap_or(10) as f64 / STEPS_PER_SEC);
        let (tx, ty) = match direction {
            Direction::Up => (cx, ly),
            Direction::Down => (cx, ry - 1),
            Direction::Left => (lx, cy),
            Direction::Right => (rx - 1, cy),
        };
        self.device
            .swipe(cx as f64, cy as f64, tx as f64, ty as f64, duration)
            .await
    }

    /// Screenshot cropped to the element's bounds (`screenshot`).
    pub async fn screenshot(&self) -> Result<image::RgbImage> {
        let (lx, ly, rx, ry) = self.bounds().await?;
        let full = self.device.screenshot().await?;
        let image_width = i64::from(full.width());
        let image_height = i64::from(full.height());
        let left = lx.clamp(0, image_width);
        let top = ly.clamp(0, image_height);
        let right = rx.clamp(left, image_width);
        let bottom = ry.clamp(top, image_height);
        let (x, y) = (left as u32, top as u32);
        let (w, h) = ((right - left) as u32, (bottom - top) as u32);
        Ok(image::imageops::crop_imm(&full, x, y, w, h).to_image())
    }

    /// Click repeatedly (up to `maxretry` times) until the element is gone
    /// (`click_gone`). Returns whether it disappeared.
    pub async fn click_gone(&self, maxretry: u32, interval: f64) -> Result<bool> {
        self.click_exists(None).await?;
        for _ in 0..maxretry {
            tokio::time::sleep(Duration::from_secs_f64(interval)).await;
            if !self.exists().await? {
                return Ok(true);
            }
            self.click_exists(None).await?;
        }
        tokio::time::sleep(Duration::from_secs_f64(interval)).await;
        Ok(!self.exists().await?)
    }
}

/// A rectangle `(left, top, right, bottom)`.
type Rect = (i64, i64, i64, i64);

/// Extract `(left, top, right, bottom)` from a bounds JSON object.
fn bounds_of(b: &Value) -> Rect {
    let g = |k: &str| b.get(k).and_then(Value::as_i64).unwrap_or(0);
    (g("left"), g("top"), g("right"), g("bottom"))
}

/// Rectangle intersection (`utils.intersect`).
fn intersect(r1: Rect, r2: Rect) -> Rect {
    (
        r1.0.max(r2.0),
        r1.1.max(r2.1),
        r1.2.min(r2.2),
        r1.3.min(r2.3),
    )
}

/// Fluent fling builder (`_Fling`).
pub struct Fling {
    obj: UiObject,
    vertical: bool,
}

impl Fling {
    /// Fling horizontally.
    pub fn horiz(mut self) -> Self {
        self.vertical = false;
        self
    }
    /// Fling vertically (default).
    pub fn vert(mut self) -> Self {
        self.vertical = true;
        self
    }
    /// Fling forward.
    pub async fn forward(&self) -> Result<bool> {
        self.obj.fling_forward(self.vertical).await
    }
    /// Fling backward.
    pub async fn backward(&self) -> Result<bool> {
        self.obj.fling_backward(self.vertical).await
    }
    /// Fling to the beginning.
    pub async fn to_beginning(&self, max_swipes: u32) -> Result<bool> {
        self.obj.fling_to_beginning(self.vertical, max_swipes).await
    }
    /// Fling to the end.
    pub async fn to_end(&self, max_swipes: u32) -> Result<bool> {
        self.obj.fling_to_end(self.vertical, max_swipes).await
    }
}

/// Maximum per-request scroll HTTP timeout (signed 32-bit milliseconds, matching
/// upstream `uiautomator2/_selector.py`).
pub const MAX_SCROLL_HTTP_TIMEOUT: Duration = Duration::from_millis(i32::MAX as u64);

fn validate_scroll_http_timeout(timeout: Duration) -> Result<Duration> {
    if timeout.is_zero() || timeout > MAX_SCROLL_HTTP_TIMEOUT {
        return Err(Error::RpcInvalid(format!(
            "http_timeout must be > 0 and at most {:.3} seconds",
            MAX_SCROLL_HTTP_TIMEOUT.as_secs_f64()
        )));
    }
    Ok(timeout)
}

/// Fluent scroll builder (`_Scroll`).
pub struct Scroll {
    obj: UiObject,
    vertical: bool,
    http_timeout: Option<Duration>,
}

impl Scroll {
    /// Scroll horizontally.
    pub fn horiz(mut self) -> Self {
        self.vertical = false;
        self
    }
    /// Scroll vertically (default).
    pub fn vert(mut self) -> Self {
        self.vertical = true;
        self
    }
    /// Override the per-request HTTP timeout for this scroll action (kept out of
    /// the selector and RPC arguments). Must be positive and at most
    /// [`MAX_SCROLL_HTTP_TIMEOUT`] (2147483.647 s).
    pub fn http_timeout(mut self, timeout: Duration) -> Self {
        self.http_timeout = Some(timeout);
        self
    }
    /// Scroll forward.
    pub async fn forward(&self, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .obj
            .rpc_with_timeout(
                "scrollForward",
                vec![json!(self.vertical), json!(steps.unwrap_or(SCROLL_STEPS))],
                self.http_timeout,
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }
    /// Scroll backward.
    pub async fn backward(&self, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .obj
            .rpc_with_timeout(
                "scrollBackward",
                vec![json!(self.vertical), json!(steps.unwrap_or(SCROLL_STEPS))],
                self.http_timeout,
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }
    /// Scroll to the beginning.
    pub async fn to_beginning(&self, max_swipes: u32, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .obj
            .rpc_with_timeout(
                "scrollToBeginning",
                vec![
                    json!(self.vertical),
                    json!(max_swipes),
                    json!(steps.unwrap_or(SCROLL_STEPS)),
                ],
                self.http_timeout,
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }
    /// Scroll to the end.
    pub async fn to_end(&self, max_swipes: u32, steps: Option<u32>) -> Result<bool> {
        Ok(self
            .obj
            .rpc_with_timeout(
                "scrollToEnd",
                vec![
                    json!(self.vertical),
                    json!(max_swipes),
                    json!(steps.unwrap_or(SCROLL_STEPS)),
                ],
                self.http_timeout,
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }
    /// Scroll until `target` is visible.
    pub async fn to(&self, target: Selector) -> Result<bool> {
        Ok(self
            .obj
            .rpc_with_timeout(
                "scrollTo",
                vec![target.to_value(), json!(self.vertical)],
                self.http_timeout,
            )
            .await?
            .as_bool()
            .unwrap_or(false))
    }
}

fn resolve_negative_index(index: i64, count: i64) -> Result<i64> {
    let resolved = count + index;
    if resolved < 0 {
        return Err(Error::UiObjectNotFound(format!(
            "index {index} is out of range, {count} elements match"
        )));
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_scroll_http_timeout() {
        assert!(validate_scroll_http_timeout(Duration::from_millis(1)).is_ok());
        assert!(validate_scroll_http_timeout(MAX_SCROLL_HTTP_TIMEOUT).is_ok());
        assert!(validate_scroll_http_timeout(Duration::ZERO).is_err());
        assert!(
            validate_scroll_http_timeout(MAX_SCROLL_HTTP_TIMEOUT + Duration::from_millis(1))
                .is_err()
        );
    }

    #[test]
    fn resolves_negative_index_with_bounds_check() {
        assert_eq!(resolve_negative_index(-1, 3).unwrap(), 2);
        assert_eq!(resolve_negative_index(-3, 3).unwrap(), 0);
        assert!(resolve_negative_index(-4, 3).is_err());
        assert!(resolve_negative_index(-1, 0).is_err());
    }

    #[test]
    fn selector_ref_display_id_handles_string_and_raw_objects() {
        let built_none = SelectorRef::Built(Selector::new());
        assert_eq!(built_none.display_id(), None);
        assert!(!built_none.has_secondary_display_id());

        let built_zero = SelectorRef::Built(Selector::new().display_id(0));
        assert_eq!(built_zero.display_id(), Some(0));
        assert!(!built_zero.has_secondary_display_id());

        let built_five = SelectorRef::Built(Selector::new().display_id(5));
        assert_eq!(built_five.display_id(), Some(5));
        assert!(built_five.has_secondary_display_id());

        let raw_str = SelectorRef::Raw(json!("ui-object-0"));
        assert_eq!(raw_str.display_id(), None);
        assert!(!raw_str.has_secondary_display_id());

        let raw_missing = SelectorRef::Raw(json!({"text": "OK"}));
        assert_eq!(raw_missing.display_id(), None);
        assert!(!raw_missing.has_secondary_display_id());

        let raw_zero = SelectorRef::Raw(json!({"displayId": 0}));
        assert_eq!(raw_zero.display_id(), Some(0));
        assert!(!raw_zero.has_secondary_display_id());

        let raw_five = SelectorRef::Raw(json!({"displayId": 5}));
        assert_eq!(raw_five.display_id(), Some(5));
        assert!(raw_five.has_secondary_display_id());

        for falsy in [json!(null), json!(false), json!(0.0), json!("")] {
            let r = SelectorRef::Raw(json!({ "displayId": falsy }));
            assert!(!r.has_secondary_display_id(), "expected falsy for {falsy}");
        }
        for truthy in [json!(true), json!(1.5), json!("5")] {
            let r = SelectorRef::Raw(json!({ "displayId": truthy }));
            assert!(r.has_secondary_display_id(), "expected truthy for {truthy}");
        }
    }

    async fn read_adb_cmd(sock: &mut tokio::net::TcpStream) -> String {
        use tokio::io::AsyncReadExt;
        let mut hdr = [0u8; 4];
        sock.read_exact(&mut hdr).await.unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&hdr).unwrap(), 16).unwrap();
        let mut buf = vec![0u8; len];
        sock.read_exact(&mut buf).await.unwrap();
        String::from_utf8(buf).unwrap()
    }

    async fn read_http_request(sock: &mut tokio::net::TcpStream) -> (String, String, Vec<u8>) {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            let n = sock.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP headers");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = head.split("\r\n");
        let req_line = lines.next().unwrap();
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap().to_string();
        let path = parts.next().unwrap().to_string();
        let content_len = lines
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let mut body = buf[header_end + 4..].to_vec();
        while body.len() < content_len {
            let n = sock.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);
        (method, path, body)
    }

    async fn write_http_ok(sock: &mut tokio::net::TcpStream, body: &[u8]) {
        use tokio::io::AsyncWriteExt;
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n",
            body.len()
        );
        sock.write_all(hdr.as_bytes()).await.unwrap();
        sock.write_all(body).await.unwrap();
        sock.flush().await.unwrap();
    }

    fn tiny_jpeg_base64() -> String {
        use base64::Engine;
        let img = image::RgbImage::from_pixel(1080, 1920, image::Rgb([10, 20, 30]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();
        base64::engine::general_purpose::STANDARD.encode(cursor.into_inner())
    }

    /// Spawn a minimal mock adb server implementing `STAT` (matching `U2_APK`)
    /// and a fake `u2.apk` HTTP/JSON-RPC endpoint recording all RPC calls.
    async fn spawn_mock_device() -> (
        Device,
        std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls_srv = calls.clone();
        let screenshot_b64 = tiny_jpeg_base64();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let calls = calls_srv.clone();
                let screenshot_b64 = screenshot_b64.clone();
                tokio::spawn(async move {
                    let cmd = read_adb_cmd(&mut sock).await;
                    if cmd == "host:version" {
                        sock.write_all(b"OKAY00040029").await.unwrap();
                        return;
                    }
                    if !cmd.starts_with("host:tport:serial:") {
                        return;
                    }
                    sock.write_all(b"OKAY").await.unwrap();
                    sock.write_all(&1u64.to_le_bytes()).await.unwrap();
                    let sub = read_adb_cmd(&mut sock).await;
                    if sub == "sync:" {
                        sock.write_all(b"OKAY").await.unwrap();
                        let mut tag = [0u8; 4];
                        sock.read_exact(&mut tag).await.unwrap();
                        assert_eq!(&tag, b"STAT");
                        let mut len_buf = [0u8; 4];
                        sock.read_exact(&mut len_buf).await.unwrap();
                        let path_len = u32::from_le_bytes(len_buf) as usize;
                        let mut path_buf = vec![0u8; path_len];
                        sock.read_exact(&mut path_buf).await.unwrap();
                        let mut reply = Vec::with_capacity(16);
                        reply.extend_from_slice(b"STAT");
                        reply.extend_from_slice(&0o100644u32.to_le_bytes());
                        reply
                            .extend_from_slice(&(crate::server::U2_APK.len() as u32).to_le_bytes());
                        reply.extend_from_slice(&1u32.to_le_bytes());
                        sock.write_all(&reply).await.unwrap();
                        return;
                    }
                    if !sub.starts_with("tcp:") {
                        return;
                    }
                    sock.write_all(b"OKAY").await.unwrap();
                    let (http_method, http_path, body) = read_http_request(&mut sock).await;
                    if http_method == "GET" && http_path == "/ping" {
                        write_http_ok(&mut sock, b"pong").await;
                        return;
                    }
                    if http_method == "POST" && http_path == "/jsonrpc/0" {
                        let req: Value = serde_json::from_slice(&body).unwrap();
                        let method = req["method"].as_str().unwrap().to_string();
                        let params = req["params"].clone();
                        calls.lock().unwrap().push((method.clone(), params.clone()));
                        let result = match method.as_str() {
                            "childByText" => json!("ui-object-text"),
                            "childByDescription" => json!("ui-object-desc"),
                            "childByInstance" => json!("ui-object-inst"),
                            "exist" | "waitForExists" | "click" | "swipe" | "gesture"
                            | "dragTo" => json!(true),
                            "deviceInfo" => json!({"displayWidth": 1080, "displayHeight": 1920}),
                            "takeScreenshot" => json!(screenshot_b64),
                            "objInfo" => {
                                let bounds = match params[0].as_str() {
                                    Some("ui-object-desc") => {
                                        json!({"left": 100, "top": 1300, "right": 500, "bottom": 1500})
                                    }
                                    _ => {
                                        json!({"left": 80, "top": 300, "right": 1000, "bottom": 420})
                                    }
                                };
                                json!({"bounds": bounds, "visibleBounds": bounds})
                            }
                            other => panic!("unexpected RPC method: {other}"),
                        };
                        let resp = serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": result,
                        }))
                        .unwrap();
                        write_http_ok(&mut sock, &resp).await;
                    }
                });
            }
        });
        let client = adbutils::AdbClient::new("127.0.0.1", port, Some(Duration::from_secs(5)));
        let adb_dev = client.device("mock");
        let dev = Device::connect(adb_dev, crate::proto::DEFAULT_SERVER_PORT)
            .await
            .unwrap();
        (dev, calls, task)
    }

    #[tokio::test]
    async fn child_handle_rejects_secondary_display_before_rpc() {
        let (d, calls, server_task) = spawn_mock_device().await;
        let d5 = d.display(5).unwrap();
        let parents = [
            d.find(Selector::new().text("Secondary").display_id(5)),
            d5.find(Selector::new().text("Secondary")),
            d5.find(
                Selector::new()
                    .resource_id("android:id/content")
                    .display_id(0),
            ),
        ];
        for parent in &parents {
            for err in [
                parent
                    .child_by_text("Settings", Selector::new(), None)
                    .await,
                parent
                    .child_by_description("pinch image", Selector::new(), None)
                    .await,
                parent.child_by_instance(0, Selector::new()).await,
            ] {
                let err = err.err().expect("expected secondary-display error");
                assert!(matches!(err, Error::RpcInvalid(_)), "got: {err}");
                assert!(
                    err.to_string().contains("default display"),
                    "unexpected message: {err}"
                );
            }
        }
        let parent = d.find(Selector::new().resource_id("android:id/content"));
        for err in [
            parent
                .child_by_text("Settings", Selector::new().display_id(5), None)
                .await,
            parent
                .child_by_description("pinch image", Selector::new().display_id(5), None)
                .await,
            parent
                .child_by_instance(0, Selector::new().display_id(5))
                .await,
        ] {
            let err = err.err().expect("expected secondary-display error");
            assert!(matches!(err, Error::RpcInvalid(_)), "got: {err}");
            assert!(
                err.to_string().contains("default display"),
                "unexpected message: {err}"
            );
        }
        assert!(calls.lock().unwrap().is_empty(), "no RPC should be sent");
        server_task.abort();
    }

    #[tokio::test]
    async fn rpc_child_string_handles_work_across_display_aware_actions() {
        let (d, calls, server_task) = spawn_mock_device().await;
        let parent = d.find(Selector::new().resource_id("android:id/content"));
        let cases = [
            (
                parent
                    .child_by_text(
                        "Settings",
                        Selector::new().class_name("android.widget.TextView"),
                        None,
                    )
                    .await
                    .unwrap(),
                "ui-object-text",
                (80, 300, 1000, 420),
            ),
            (
                parent
                    .child_by_description(
                        "pinch image",
                        Selector::new().class_name("android.widget.ImageView"),
                        None,
                    )
                    .await
                    .unwrap(),
                "ui-object-desc",
                (100, 1300, 500, 1500),
            ),
            (
                parent
                    .child_by_instance(0, Selector::new().class_name("android.widget.TextView"))
                    .await
                    .unwrap(),
                "ui-object-inst",
                (80, 300, 1000, 420),
            ),
        ];

        for (child, handle, expected_bounds) in cases {
            assert_eq!(child.sel(), json!(handle));
            assert_eq!(child.selector.display_id(), None);
            assert!(!child.selector.has_secondary_display_id());
            assert!(child.exists().await.unwrap());
            assert_eq!(child.bounds().await.unwrap(), expected_bounds);
            assert_eq!(child.child(Selector::new().text("x")).sel(), json!(handle));
            assert_eq!(
                child.sibling(Selector::new().text("x")).sel(),
                json!(handle)
            );
            assert!(matches!(
                child.get(0).await,
                Err(Error::UiObjectNotFound(_))
            ));

            let (lx, ly, rx, ry) = expected_bounds;
            let (cx, cy) = ((lx + rx) / 2, (ly + ry) / 2);

            calls.lock().unwrap().clear();
            child.click(Some(0.0)).await.unwrap();
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &("click".to_string(), json!([cx, cy]))
            );

            calls.lock().unwrap().clear();
            child.long_click(0.4, Some(0.0)).await.unwrap();
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &("click".to_string(), json!([cx, cy, 400]))
            );

            calls.lock().unwrap().clear();
            child
                .swipe_direction(Direction::Up, Some(15))
                .await
                .unwrap();
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &("swipe".to_string(), json!([cx, cy, cx, ly, 15]))
            );

            calls.lock().unwrap().clear();
            let cropped = child.screenshot().await.unwrap();
            assert_eq!(cropped.dimensions(), ((rx - lx) as u32, (ry - ly) as u32));
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &("takeScreenshot".to_string(), json!([1, 80]))
            );

            calls.lock().unwrap().clear();
            child
                .gesture((0.5, 0.5), (0.6, 0.6), (0.4, 0.4), (0.3, 0.3), 20)
                .await
                .unwrap();
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &(
                    "gesture".to_string(),
                    json!([
                        handle,
                        {"x": 540, "y": 960},
                        {"x": 648, "y": 1152},
                        {"x": 432, "y": 768},
                        {"x": 324, "y": 576},
                        20,
                    ]),
                )
            );

            calls.lock().unwrap().clear();
            child.drag_to(540, 960, 0.01).await.unwrap();
            assert_eq!(
                calls.lock().unwrap().last().unwrap(),
                &("dragTo".to_string(), json!([handle, 540, 960, 2]))
            );
        }
        server_task.abort();
    }
}
