//! HTML step report. Redesign of `uiautomator2/ext/htmlreport`.
//!
//! The Python version monkeypatches `Device.click`/`long_click` and walks the
//! call stack — neither has a Rust analog. Here the report is an **explicit
//! recorder**: call [`HtmlReport::record_click`] instead of `device.click` to
//! capture an annotated screenshot for each step, then [`HtmlReport::write`].

use std::path::{Path, PathBuf};

use crate::device::Device;
use crate::errors::Result;

/// One recorded step.
struct Step {
    action: String,
    x: i64,
    y: i64,
    image: Option<String>, // relative filename, if a screenshot was captured
}

/// Accumulates steps and writes an HTML report (`HTMLReport`).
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
        self.steps.push(Step {
            action: action.into(),
            x,
            y,
            image: None,
        });
    }

    /// Capture an annotated screenshot, record the step, then perform the click.
    /// Mirrors the patched `Device.click` (`image` feature required).
    #[cfg(feature = "image")]
    pub async fn record_click(&mut self, device: &Device, x: f64, y: f64) -> Result<()> {
        let (ax, ay) = (x as i64, y as i64);
        let mut img = device.screenshot().await?;
        mark_point(&mut img, ax, ay);
        std::fs::create_dir_all(&self.dir)?;
        let name = format!("step_{}.png", self.steps.len());
        img.save(self.dir.join(&name))
            .map_err(|e| crate::errors::Error::Http(format!("save png: {e}")))?;
        self.steps.push(Step {
            action: "click".into(),
            x: ax,
            y: ay,
            image: Some(name),
        });
        device.click(x, y).await
    }

    /// Write `index.html` into the report directory (`generate_report`).
    pub fn write(&self) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let mut html =
            String::from("<!doctype html><meta charset=utf-8><title>uiautomator2 report</title>");
        html.push_str("<style>body{font-family:sans-serif}li{margin:8px 0}img{max-width:320px;border:1px solid #ccc}</style>");
        html.push_str("<h1>Steps</h1><ol>");
        for s in &self.steps {
            html.push_str(&format!(
                "<li>{} @ ({}, {})",
                escape_html(&s.action),
                s.x,
                s.y
            ));
            if let Some(img) = &s.image {
                html.push_str(&format!("<br><img src=\"{img}\">"));
            }
            html.push_str("</li>");
        }
        html.push_str("</ol>");
        let index = self.dir.join("index.html");
        std::fs::write(&index, html)?;
        Ok(index)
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

/// Where the report will be written.
impl HtmlReport {
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::escape_html;

    #[test]
    fn escapes_html_text() {
        assert_eq!(
            escape_html("<script>alert('x')</script> & \"text\""),
            "&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;text&quot;"
        );
    }
}
