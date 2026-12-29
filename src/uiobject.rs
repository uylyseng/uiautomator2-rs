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

    /// Find a child by exact text, searching within `child` (`childByText`).
    /// `allow_scroll_search` enables scrolling to find it.
    pub async fn child_by_text(
        &self,
        txt: &str,
        child: Selector,
        allow_scroll_search: Option<bool>,
    ) -> Result<UiObject> {
        let mut extra = vec![child.to_value(), json!(txt)];
        if let Some(a) = allow_scroll_search {
            extra.push(json!(a));
        }
        let v = self.rpc("childByText", extra).await?;
        Ok(UiObject::from_raw(self.device.clone(), v))
    }

    /// Find a child by exact content-description (`childByDescription`).
    pub async fn child_by_description(
        &self,
        txt: &str,
        child: Selector,
        allow_scroll_search: Option<bool>,
    ) -> Result<UiObject> {
        let mut extra = vec![child.to_value(), json!(txt)];
        if let Some(a) = allow_scroll_search {
            extra.push(json!(a));
        }
        let v = self.rpc("childByDescription", extra).await?;
        Ok(UiObject::from_raw(self.device.clone(), v))
    }

    /// Find the `inst`-th child matching `child` (`childByInstance`).
    pub async fn child_by_instance(&self, inst: i64, child: Selector) -> Result<UiObject> {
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
}
