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
/// Uses a coarse-to-fine pyramid (`4×`/`2×` downscale + full-resolution ROI
/// refinement) when the images are large enough, falling back to full-res search
/// for small inputs or weak coarse peaks.
pub fn match_in(screen: &RgbImage, template: &RgbImage) -> Option<Match> {
    if template.width() == 0
        || template.height() == 0
        || template.width() > screen.width()
        || template.height() > screen.height()
    {
        return None;
    }
    let s: GrayImage = image::imageops::grayscale(screen);
    let t: GrayImage = image::imageops::grayscale(template);
    match_in_pyramid(&s, &t)
}

fn match_in_exact(screen: &GrayImage, template: &GrayImage) -> Option<Match> {
    if template.width() == 0
        || template.height() == 0
        || template.width() > screen.width()
        || template.height() > screen.height()
    {
        return None;
    }
    let result = match_template(
        screen,
        template,
        MatchTemplateMethod::CrossCorrelationNormalized,
    );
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

fn match_in_pyramid(screen: &GrayImage, template: &GrayImage) -> Option<Match> {
    let (sw, sh) = (screen.width(), screen.height());
    let (tw, th) = (template.width(), template.height());
    let factor = if tw >= 32 && th >= 32 && sw >= 160 && sh >= 160 {
        4u32
    } else if tw >= 24 && th >= 24 && sw >= 120 && sh >= 120 {
        2u32
    } else {
        return match_in_exact(screen, template);
    };

    let (small_sw, small_sh) = ((sw / factor).max(1), (sh / factor).max(1));
    let (small_tw, small_th) = ((tw / factor).max(1), (th / factor).max(1));
    let small_s = image::imageops::resize(
        screen,
        small_sw,
        small_sh,
        image::imageops::FilterType::Triangle,
    );
    let small_t = image::imageops::resize(
        template,
        small_tw,
        small_th,
        image::imageops::FilterType::Triangle,
    );

    if let Some(coarse) = match_in_exact(&small_s, &small_t) {
        if coarse.confidence >= 0.5 {
            let pad = factor * 4;
            let est_x = (coarse.rect.0.max(0) as u32).saturating_mul(factor);
            let est_y = (coarse.rect.1.max(0) as u32).saturating_mul(factor);
            let rx0 = est_x.saturating_sub(pad);
            let ry0 = est_y.saturating_sub(pad);
            let rx1 = est_x.saturating_add(tw + pad).min(sw);
            let ry1 = est_y.saturating_add(th + pad).min(sh);
            if rx1.saturating_sub(rx0) >= tw && ry1.saturating_sub(ry0) >= th {
                let roi =
                    image::imageops::crop_imm(screen, rx0, ry0, rx1 - rx0, ry1 - ry0).to_image();
                if let Some(local) = match_in_exact(&roi, template) {
                    if local.confidence >= 0.5 {
                        let ox = rx0 as i64;
                        let oy = ry0 as i64;
                        return Some(Match {
                            confidence: local.confidence,
                            center: (local.center.0 + ox, local.center.1 + oy),
                            rect: (
                                local.rect.0 + ox,
                                local.rect.1 + oy,
                                local.rect.2 + ox,
                                local.rect.3 + oy,
                            ),
                        });
                    }
                }
            }
        }
    }
    match_in_exact(screen, template)
}

/// Locate `template` within `screen` across multiple scale factors (e.g. `&[0.9, 1.0, 1.1]`),
/// returning the highest-confidence match. Mirrors Python `findit` multi-scale matching.
pub fn match_in_multiscale(
    screen: &RgbImage,
    template: &RgbImage,
    scales: &[f32],
) -> Option<Match> {
    if template.width() == 0 || template.height() == 0 {
        return None;
    }
    let mut best: Option<Match> = None;
    for &scale in scales {
        if !(scale.is_finite() && scale > 0.0) {
            continue;
        }
        let candidate = if (scale - 1.0).abs() < f32::EPSILON {
            match_in(screen, template)
        } else {
            let nw = (template.width() as f32 * scale).round().max(1.0) as u32;
            let nh = (template.height() as f32 * scale).round().max(1.0) as u32;
            if nw > screen.width() || nh > screen.height() {
                continue;
            }
            let resized =
                image::imageops::resize(template, nw, nh, image::imageops::FilterType::Triangle);
            match_in(screen, &resized)
        };
        if let Some(m) = candidate {
            if match best {
                None => true,
                Some(b) => m.confidence > b.confidence,
            } {
                best = Some(m);
            }
        }
    }
    best
}

impl Device {
    /// Best match of `template` against a fresh screenshot (`match`).
    pub async fn image_match(&self, template: &RgbImage) -> Result<Option<Match>> {
        let screen = self.screenshot().await?;
        Ok(match_in(&screen, template))
    }

    /// Best multi-scale match of `template` across `[0.9, 1.0, 1.1]` against a
    /// fresh screenshot.
    pub async fn image_match_multiscale(&self, template: &RgbImage) -> Result<Option<Match>> {
        let screen = self.screenshot().await?;
        Ok(match_in_multiscale(&screen, template, &[0.9, 1.0, 1.1]))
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

    #[test]
    fn multiscale_finds_scaled_patch() {
        // 16x16 high-contrast quadrant pattern (resizes cleanly without 1px moire).
        let mut template = RgbImage::from_pixel(16, 16, Rgb([30, 30, 30]));
        for y in 0..8 {
            for x in 0..8 {
                template.put_pixel(x, y, Rgb([240, 240, 240]));
                template.put_pixel(x + 8, y + 8, Rgb([200, 200, 200]));
            }
        }
        let scaled =
            image::imageops::resize(&template, 20, 20, image::imageops::FilterType::Triangle);
        let mut screen = RgbImage::from_pixel(80, 80, Rgb([120, 120, 120]));
        for y in 0..20 {
            for x in 0..20 {
                screen.put_pixel(30 + x, 20 + y, *scaled.get_pixel(x, y));
            }
        }
        let m = match_in_multiscale(&screen, &template, &[0.8, 1.0, 1.25]).unwrap();
        assert!(m.confidence > 0.9, "confidence {}", m.confidence);
        assert_eq!(m.center, (40, 30));
    }

    #[test]
    fn pyramid_finds_large_patch_accurately() {
        let mut template = RgbImage::from_pixel(48, 48, Rgb([25, 25, 25]));
        for y in 0..24 {
            for x in 0..24 {
                template.put_pixel(x, y, Rgb([245, 245, 245]));
                template.put_pixel(x + 24, y + 24, Rgb([190, 190, 190]));
            }
        }
        let mut screen = RgbImage::from_pixel(320, 480, Rgb([110, 110, 110]));
        for y in 0..48 {
            for x in 0..48 {
                screen.put_pixel(173 + x, 291 + y, *template.get_pixel(x, y));
            }
        }
        let m = match_in(&screen, &template).unwrap();
        assert!(m.confidence > 0.98, "confidence {}", m.confidence);
        assert_eq!(m.center, (197, 315));
    }
}
