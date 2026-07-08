//! `UiObject` — a lazily-resolved UI element query. Port of the `UiObject` class
//! in `uiautomator2/_selector.py`. Nearly every RPC takes the serialized selector
//! as its first parameter.

use std::time::Duration;

use serde_json::{json, Value};

use crate::device::Device;
use crate::errors::{Error, Result};
use crate::proto::SCROLL_STEPS;
use crate::selector::Selector;

/// A selector bound to a device. Cheap to clone.
#[derive(Clone)]
pub struct UiObject {
    device: Device,
    selector: Selector,
}

impl UiObject {
    pub(crate) fn new(device: Device, selector: Selector) -> Self {
        Self { device, selector }
    }

    fn sel(&self) -> Value {
        self.selector.to_value()
    }

    async fn rpc(&self, method: &str, mut extra: Vec<Value>) -> Result<Value> {
        let mut params = vec![self.sel()];
        params.append(&mut extra);
        self.device.jsonrpc(method, Value::Array(params)).await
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
        let g = |k: &str| b.get(k).and_then(Value::as_i64).unwrap_or(0);
        Ok((g("left"), g("top"), g("right"), g("bottom")))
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
            Err(Error::UiObjectNotFound(format!("{:?}", self.selector)))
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
    pub async fn click_exists(&self, timeout: Option<f64>) -> Result<bool> {
        if self.wait(true, Some(timeout.unwrap_or(0.0))).await? {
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
            vec![json!(x), json!(y), json!((duration * 200.0) as i64)],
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

    /// Narrow to a child matching `sel` (`child`).
    pub fn child(&self, sel: Selector) -> UiObject {
        UiObject::new(self.device.clone(), self.selector.clone().child(sel))
    }

    /// Narrow to a sibling matching `sel` (`sibling`).
    pub fn sibling(&self, sel: Selector) -> UiObject {
        UiObject::new(self.device.clone(), self.selector.clone().sibling(sel))
    }

    /// Select a specific instance by index (`__getitem__`). Negative indexes
    /// count from the end (resolved via `count`).
    pub async fn get(&self, index: i64) -> Result<UiObject> {
        let idx = if index < 0 {
            self.count().await? + index
        } else {
            index
        };
        let mut sel = self.selector.clone();
        sel.update_instance(idx);
        Ok(UiObject::new(self.device.clone(), sel))
    }

    // ---- scroll / fling ------------------------------------------------------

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
}
