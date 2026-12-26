//! HTML step report. Port of `uiautomator2/ext/htmlreport` as an explicit,
//! zero-JS-framework recorder writing both `index.html` and `steps.json`.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::device::Device;
use crate::errors::Result;

/// One recorded step (also serialized into `steps.json`).
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub index: usize,
    pub timestamp: String,
    pub action: String,
    pub x: i64,
    pub y: i64,
    pub ok: bool,
    pub note: Option<String>,
    pub image: Option<String>,
}

/// Accumulates steps and writes `index.html` + `steps.json` (`HTMLReport`).
pub struct HtmlReport {
    dir: PathBuf,
    steps: Vec<Step>,
}

impl HtmlReport {
    /// Create a report writing into `dir` (created on [`write`](Self::write)).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            steps: Vec::new(),
        }
    }

    /// Record a step without a screenshot.
    pub fn add_step(&mut self, action: impl Into<String>, x: i64, y: i64) {
        self.add_step_with_status(action, x, y, true, None);
    }

    /// Record a step with explicit pass/fail status and optional note.
    pub fn add_step_with_status(
        &mut self,
        action: impl Into<String>,
        x: i64,
        y: i64,
        ok: bool,
        note: Option<String>,
    ) {
        self.steps.push(Step {
            index: self.steps.len() + 1,
            timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            action: action.into(),
            x,
            y,
            ok,
            note,
            image: None,
        });
    }

    /// Capture an annotated screenshot, record the step, then perform the click.
    #[cfg(feature = "image")]
    pub async fn record_click(&mut self, device: &Device, x: f64, y: f64) -> Result<()> {
        let (ax, ay) = (x as i64, y as i64);
        let name = self.save_marked_screenshot(device, ax, ay).await?;
        let res = device.click(x, y).await;
        self.steps.push(Step {
            index: self.steps.len() + 1,
            timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            action: "click".into(),
            x: ax,
            y: ay,
            ok: res.is_ok(),
            note: res.as_ref().err().map(ToString::to_string),
            image: Some(name),
        });
        res
    }

    /// Capture an annotated screenshot, record the step, then perform a long click.
    #[cfg(feature = "image")]
    pub async fn record_long_click(
        &mut self,
        device: &Device,
        x: f64,
        y: f64,
        duration: f64,
    ) -> Result<()> {
        let (ax, ay) = (x as i64, y as i64);
        let name = self.save_marked_screenshot(device, ax, ay).await?;
        let res = device.long_click(x, y, duration).await;
        self.steps.push(Step {
            index: self.steps.len() + 1,
            timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            action: format!("long_click({duration:.2}s)"),
            x: ax,
            y: ay,
            ok: res.is_ok(),
            note: res.as_ref().err().map(ToString::to_string),
            image: Some(name),
        });
        res
    }

    #[cfg(feature = "image")]
    async fn save_marked_screenshot(&self, device: &Device, ax: i64, ay: i64) -> Result<String> {
        let mut img = device.screenshot().await?;
        mark_point(&mut img, ax, ay);
        std::fs::create_dir_all(&self.dir)?;
        let name = format!("step_{}.png", self.steps.len() + 1);
        img.save(self.dir.join(&name))
            .map_err(|e| crate::errors::Error::Http(format!("save png: {e}")))?;
        Ok(name)
    }

    /// Write `index.html` and `steps.json` into the report directory (`generate_report`).
    pub fn write(&self) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let passed = self.steps.iter().filter(|s| s.ok).count();
        let failed = self.steps.len() - passed;

        let json_path = self.dir.join("steps.json");
        std::fs::write(&json_path, serde_json::to_vec_pretty(&self.steps)?)?;

        let mut html = String::from(
            "<!doctype html><meta charset=utf-8><title>uiautomator2 report</title>\
             <style>body{font-family:system-ui,sans-serif;max-width:900px;margin:24px auto;padding:0 16px}\
             .summary{background:#f1f5f9;padding:12px 16px;border-radius:8px;margin-bottom:16px}\
             .step{border:1px solid #e2e8f0;border-radius:8px;padding:12px;margin:10px 0}\
             .badge{display:inline-block;padding:2px 8px;border-radius:999px;font-size:12px;color:#fff}\
             .ok{background:#16a34a}.fail{background:#dc2626}.meta{color:#64748b;font-size:12px}\
             img{max-width:320px;border:1px solid #cbd5e1;margin-top:8px}</style>",
        );
        html.push_str(&format!(
            "<h1>uiautomator2 Report</h1>\
             <div class=\"summary\">Total: <b>{}</b> · Passed: <b>{passed}</b> · Failed: <b>{failed}</b> · \
             <a href=\"steps.json\">steps.json</a></div>",
            self.steps.len()
        ));
        for s in &self.steps {
            let (cls, label) = if s.ok { ("ok", "OK") } else { ("fail", "FAIL") };
            html.push_str(&format!(
                "<div class=\"step\"><span class=\"badge {cls}\">{label}</span> \
                 <b>#{idx} {act}</b> @ ({x}, {y}) <span class=\"meta\">{ts}</span>",
                idx = s.index,
                act = escape_html(&s.action),
                x = s.x,
                y = s.y,
                ts = escape_html(&s.timestamp),
            ));
            if let Some(note) = &s.note {
                html.push_str(&format!("<p>{}</p>", escape_html(note)));
            }
            if let Some(img) = &s.image {
                html.push_str(&format!("<br><img src=\"{}\">", escape_html(img)));
            }
            html.push_str("</div>");
        }
        let index = self.dir.join("index.html");
        std::fs::write(&index, html)?;
        Ok(index)
    }

    /// Where the report will be written.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Recorded steps slice.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Draw a simple red crosshair at (x, y) (`mark_point`).
#[cfg(feature = "image")]
fn mark_point(img: &mut image::RgbImage, x: i64, y: i64) {
    let red = image::Rgb([255, 0, 0]);
    let (w, h) = (img.width() as i64, img.height() as i64);
    for d in -12..=12 {
        for (px, py) in [(x + d, y), (x, y + d)] {
            if px >= 0 && px < w && py >= 0 && py < h {
                img.put_pixel(px as u32, py as u32, red);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html_text() {
        assert_eq!(
            escape_html("<script>alert('x')</script> & \"text\""),
            "&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;text&quot;"
        );
    }

    #[test]
    fn writes_html_and_steps_json() {
        let dir = std::env::temp_dir().join(format!("u2rs-report-test-{}", std::process::id()));
        let mut r = HtmlReport::new(&dir);
        r.add_step("click", 100, 200);
        r.add_step_with_status("assert", 0, 0, false, Some("<boom>".into()));
        let index = r.write().unwrap();
        let html = std::fs::read_to_string(&index).unwrap();
        let json = std::fs::read_to_string(dir.join("steps.json")).unwrap();
        assert!(html.contains("Passed: <b>1</b>"));
        assert!(html.contains("Failed: <b>1</b>"));
        assert!(html.contains("&lt;boom&gt;"));
        assert!(json.contains("\"action\": \"click\""));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
