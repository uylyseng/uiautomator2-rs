//! Background UI watchers. Port of `uiautomator2/watcher.py`.
//!
//! A watcher fires when **all** of its xpaths are present, running a typed action
//! (click a matched element, press a key, or invoke a callback). The Python
//! signature-based dependency injection is replaced with explicit typed actions.
//! Requires the `xpath` feature.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::device::Device;
use crate::errors::Result;
use crate::xpath::PageSource;

/// What a watcher does when it fires.
#[derive(Clone)]
enum Action {
    /// Click the element matched by the given xpath.
    Click(String),
    /// Press a key (e.g. `"back"`).
    Press(String),
    /// Invoke a callback.
    Call(Arc<dyn Fn() + Send + Sync>),
}

#[derive(Clone)]
struct Registration {
    name: String,
    xpaths: Vec<String>,
    action: Action,
}

/// A resolved action to perform after the (non-Send) page source is dropped.
enum Pending {
    Click(i64, i64),
    Press(String),
    Call(Arc<dyn Fn() + Send + Sync>),
}

/// Shared watcher state owned by [`Device`] so repeated `d.watcher()` calls see the same rules.
#[derive(Default)]
pub(crate) struct WatcherState {
    registrations: Mutex<Vec<Registration>>,
    running: AtomicBool,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

/// Manages background watchers for a device (`Watcher`).
#[derive(Clone)]
pub struct Watcher {
    device: Device,
    state: Arc<WatcherState>,
}

impl Watcher {
    pub(crate) fn new(device: Device, state: Arc<WatcherState>) -> Self {
        Self { device, state }
    }

    /// Begin a watcher registration keyed by `name` (`when`).
    pub fn when(&self, name: impl Into<String>, xpath: impl Into<String>) -> WatcherBuilder {
        WatcherBuilder {
            watcher: self.clone(),
            name: name.into(),
            xpaths: vec![xpath.into()],
        }
    }

    fn register(&self, reg: Registration) {
        self.state.registrations.lock().unwrap().push(reg);
    }

    /// Remove a watcher by name (`remove`).
    pub fn remove(&self, name: &str) {
        self.state
            .registrations
            .lock()
            .unwrap()
            .retain(|r| r.name != name);
    }

    /// Run one polling pass, firing any watcher whose xpaths all match
    /// (`run`). Returns whether anything fired.
    pub async fn run(&self) -> Result<bool> {
        let max_depth = self.device.settings().max_depth;
        let xml = self.device.dump_hierarchy(false, max_depth).await?;
        let regs = self.state.registrations.lock().unwrap().clone();

        // Resolve every action while the (non-Send) parsed source is alive, then
        // drop it before performing the async device operations.
        let pending: Vec<Pending> = {
            let source = PageSource::parse(&xml)?;
            let mut pending = Vec::new();
            for reg in &regs {
                let mut all_match = true;
                let mut last_matches = Vec::new();
                for xp in &reg.xpaths {
                    let hits = source.query(xp)?;
                    if hits.is_empty() {
                        all_match = false;
                        break;
                    }
                    last_matches = hits;
                }
                if !all_match {
                    continue;
                }
                match &reg.action {
                    Action::Click(xp) => {
                        let coord = if reg.xpaths.last() == Some(xp) {
                            last_matches.into_iter().next().and_then(|e| e.center())
                        } else {
                            source
                                .query(xp)?
                                .into_iter()
                                .next()
                                .and_then(|e| e.center())
                        };
                        if let Some((x, y)) = coord {
                            pending.push(Pending::Click(x, y));
                        }
                    }
                    Action::Press(key) => pending.push(Pending::Press(key.clone())),
                    Action::Call(f) => pending.push(Pending::Call(f.clone())),
                }
            }
            pending
        };

        let fired = !pending.is_empty();
        for p in pending {
            match p {
                Pending::Click(x, y) => self.device.click(x as f64, y as f64).await?,
                Pending::Press(key) => self.device.press(&key).await?,
                Pending::Call(f) => f(),
            }
        }
        Ok(fired)
    }

    /// Start polling in the background every `interval` (`start`).
    pub fn start(&self, interval: Duration) {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return; // already running
        }
        let this = self.clone();
        let handle = tokio::spawn(async move {
            while this.state.running.load(Ordering::SeqCst) {
                if let Err(error) = this.run().await {
                    log::error!("watcher polling stopped after an error: {error}");
                    this.state.running.store(false, Ordering::SeqCst);
                    break;
                }
                tokio::time::sleep(interval).await;
            }
        });
        *self.state.task.lock().unwrap() = Some(handle);
    }

    /// Stop background polling (`stop`).
    pub fn stop(&self) {
        self.state.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.state.task.lock().unwrap().take() {
            h.abort();
        }
    }

    /// Whether the background loop is running (`running`).
    pub fn is_running(&self) -> bool {
        self.state.running.load(Ordering::SeqCst)
    }

    /// Sleep for `duration`, polling registered watchers every 500 ms
    /// (mirrors `d.xpath.sleep_watch`).
    pub async fn sleep_watch(&self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let _ = self.run().await?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(remaining.min(Duration::from_millis(500))).await;
        }
        Ok(())
    }
}

/// Accumulates xpaths for a watcher, then attaches an action.
pub struct WatcherBuilder {
    watcher: Watcher,
    name: String,
    xpaths: Vec<String>,
}

impl WatcherBuilder {
    /// Require another xpath to also be present (`when`).
    pub fn when(mut self, xpath: impl Into<String>) -> Self {
        self.xpaths.push(xpath.into());
        self
    }

    /// Click the element matched by the last xpath (`click`).
    pub fn click(self) {
        let click_xpath = self.xpaths.last().cloned().unwrap_or_default();
        self.watcher.register(Registration {
            name: self.name,
            xpaths: self.xpaths,
            action: Action::Click(click_xpath),
        });
    }

    /// Press `key` when triggered (`press`).
    pub fn press(self, key: impl Into<String>) {
        self.watcher.register(Registration {
            name: self.name,
            xpaths: self.xpaths,
            action: Action::Press(key.into()),
        });
    }

    /// Invoke `f` when triggered (`call`).
    pub fn call<F: Fn() + Send + Sync + 'static>(self, f: F) {
        self.watcher.register(Registration {
            name: self.name,
            xpaths: self.xpaths,
            action: Action::Call(Arc::new(f)),
        });
    }
}

impl Device {
    /// The background watcher manager shared across clones of this device (`d.watcher`).
    pub fn watcher(&self) -> Watcher {
        Watcher::new(self.clone(), self.shared_watcher())
    }

    /// Poll watchers until none fire for `stable` seconds, or `timeout` elapses.
    /// Mirrors `WatchContext.wait_stable`. Uses the given [`Watcher`].
    pub async fn wait_stable(
        &self,
        watcher: &Watcher,
        stable: Duration,
        timeout: Duration,
    ) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        let mut last_fire = Instant::now();
        loop {
            let fired = watcher.run().await?;
            if fired {
                last_fire = Instant::now();
            } else if last_fire.elapsed() >= stable {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

impl crate::xpath::XPathSelector {
    /// Poll `watcher` while waiting for the element, then click its center.
    pub async fn click_watched(&self, watcher: &Watcher, timeout: f64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            if let Some(el) = self.get().await? {
                let (x, y) = el.center().ok_or_else(|| {
                    crate::errors::Error::XPathElementNotFound("element has no bounds".into())
                })?;
                return self.device().click(x as f64, y as f64).await;
            }
            let _ = watcher.run().await?;
            if Instant::now() >= deadline {
                return Err(crate::errors::Error::XPathElementNotFound(
                    self.raw().to_string(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_state_retains_and_removes_rules() {
        let state = Arc::new(WatcherState::default());
        state.registrations.lock().unwrap().push(Registration {
            name: "popup".into(),
            xpaths: vec!["//Button[@text='OK']".into()],
            action: Action::Press("back".into()),
        });
        assert_eq!(state.registrations.lock().unwrap().len(), 1);
        state
            .registrations
            .lock()
            .unwrap()
            .retain(|r| r.name != "popup");
        assert!(state.registrations.lock().unwrap().is_empty());
    }
}
