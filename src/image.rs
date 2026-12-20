//! Image template matching. Port of `uiautomator2/image.py` (`ImageX`), using
//! the pure-Rust `imageproc` crate in place of OpenCV. Requires the `image`
//! feature.

use std::path::Path;
use std::time::{Duration, Instant};

use image::{GrayImage, RgbImage};
use imageproc::template_matching::{find_extremes, match_template, MatchTemplateMethod};

use crate::device::Device;
use crate::errors::{Error, Result};

/// A template-match result.
#[derive(Debug, Clone, Copy)]
pub struct Match {
    /// Normalized cross-correlation score in `[0, 1]` (higher is better).
    pub confidence: f32,
    /// Center of the matched region, in screen pixels.
    pub center: (i64, i64),
    /// Matched region `(left, top, right, bottom)`.
    pub rect: (i64, i64, i64, i64),
}

/// Locate `template` within `screen` via normalized cross-correlation.
pub fn match_in(screen: &RgbImage, template: &RgbImage) -> Option<Match> {
    if template.width() == 0
        || template.height() == 0
        || template.width() > screen.width()
        || template.height() > screen.height()
    {
        return None;
    }
    let s: GrayImage = image::DynamicImage::ImageRgb8(screen.clone()).to_luma8();
    let t: GrayImage = image::DynamicImage::ImageRgb8(template.clone()).to_luma8();
    let result = match_template(&s, &t, MatchTemplateMethod::CrossCorrelationNormalized);
    let extremes = find_extremes(&result);
    let (x, y) = (
        extremes.max_value_location.0 as i64,
        extremes.max_value_location.1 as i64,
    );
    let (tw, th) = (template.width() as i64, template.height() as i64);
    Some(Match {
        confidence: extremes.max_value,
        center: (x + tw / 2, y + th / 2),
        rect: (x, y, x + tw, y + th),
    })
}

impl Device {
    /// Best match of `template` against a fresh screenshot (`match`).
    pub async fn image_match(&self, template: &RgbImage) -> Result<Option<Match>> {
        let screen = self.screenshot().await?;
        Ok(match_in(&screen, template))
    }

    /// Poll until `template` matches with `confidence >= threshold`, or timeout
    /// (`wait`).
    pub async fn image_wait(
        &self,
        template: &RgbImage,
        timeout: f64,
        threshold: f32,
    ) -> Result<Option<Match>> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            if let Some(m) = self.image_match(template).await? {
                if m.confidence >= threshold {
                    return Ok(Some(m));
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Wait for `template`, then tap its center (`click`).
    pub async fn image_click(
        &self,
        template: &RgbImage,
        timeout: f64,
        threshold: f32,
    ) -> Result<bool> {
        match self.image_wait(template, timeout, threshold).await? {
            Some(m) => {
                self.click(m.center.0 as f64, m.center.1 as f64).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Load a template from a file and click it (`click` with a path).
    pub async fn image_click_file(
        &self,
        path: &Path,
        timeout: f64,
        threshold: f32,
    ) -> Result<bool> {
        let template = image::open(path)
            .map_err(|e| Error::Http(format!("cannot open template {}: {e}", path.display())))?
            .to_rgb8();
        self.image_click(&template, timeout, threshold).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A 10x10 patch with internal structure (needed so normalized
    /// cross-correlation has a unique maximum).
    fn patterned_template() -> RgbImage {
        let mut t = RgbImage::from_pixel(10, 10, Rgb([30, 30, 30]));
        for y in 0..10 {
            for x in 0..10 {
                if (x + y) % 2 == 0 {
                    t.put_pixel(x, y, Rgb([240, 240, 240]));
                }
            }
        }
        t
    }

    #[test]
    fn finds_embedded_patch() {
        let template = patterned_template();
        // Gray screen with the patterned patch embedded at (40, 30).
        let mut screen = RgbImage::from_pixel(100, 100, Rgb([120, 120, 120]));
        for y in 0..10 {
            for x in 0..10 {
                screen.put_pixel(40 + x, 30 + y, *template.get_pixel(x, y));
            }
        }
        let m = match_in(&screen, &template).unwrap();
        assert!(m.confidence > 0.9, "confidence {}", m.confidence);
        assert_eq!(m.center, (45, 35));
    }

    #[test]
    fn template_larger_than_screen_is_none() {
        let screen = RgbImage::from_pixel(10, 10, Rgb([0, 0, 0]));
        let template = RgbImage::from_pixel(20, 20, Rgb([0, 0, 0]));
        assert!(match_in(&screen, &template).is_none());
    }

    #[test]
    fn empty_template_is_none() {
        let screen = RgbImage::from_pixel(10, 10, Rgb([0, 0, 0]));
        let template = RgbImage::new(0, 0);
        assert!(match_in(&screen, &template).is_none());
    }
}
