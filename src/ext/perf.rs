//! Performance sampling. Port of `uiautomator2/ext/perf` (shell-parsing subset:
//! memory PSS + CPU%). Chart rendering is deferred.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::Mutex;

use regex::Regex;

use super::escape_html;
use crate::device::Device;
use crate::errors::Result;

/// Samples memory/CPU for a package via adb shell parsing (`Perf`).
pub struct Perf {
    device: Device,
    package_name: String,
    /// Previous CPU raw jiffies per pid, for delta computation.
    cpu_prev: Mutex<HashMap<i32, (i64, i64, i64)>>,
}

impl Perf {
    /// Create a sampler for `package_name`.
    pub fn new(device: Device, package_name: impl Into<String>) -> Self {
        Self {
            device,
            package_name: package_name.into(),
            cpu_prev: Mutex::new(HashMap::new()),
        }
    }

    /// Total PSS in KB (`memory`), via `dumpsys meminfo`.
    pub async fn memory(&self) -> Result<i64> {
        static MEM: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"TOTAL(?:\s+PSS)?:?\s+(\d+)").unwrap());
        let out = self
            .device
            .adb()
            .shell(["dumpsys", "meminfo", &self.package_name])
            .await?;
        Ok(MEM
            .captures(&out)
            .and_then(|c| c[1].parse().ok())
            .unwrap_or(0))
    }

    /// Process and system CPU percentages `(pcpu, scpu)` for `pid` (`cpu`).
    /// The first call seeds a baseline; call again after a short delay for a rate.
    pub async fn cpu(&self, pid: i32) -> Result<(f64, f64)> {
        let (t2, idle2, p2) = self.cpu_raw(pid).await?;
        let prev = self.cpu_prev.lock().unwrap().get(&pid).copied();
        let (t1, idle1, p1) = match prev {
            Some(v) => v,
            None => {
                // Seed and take a second sample after a short delay.
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let (t, idle, p) = (t2, idle2, p2);
                self.cpu_prev.lock().unwrap().insert(pid, (t, idle, p));
                let (t2b, idle2b, p2b) = self.cpu_raw(pid).await?;
                self.cpu_prev
                    .lock()
                    .unwrap()
                    .insert(pid, (t2b, idle2b, p2b));
                return Ok(compute_cpu((t, idle, p), (t2b, idle2b, p2b)));
            }
        };
        self.cpu_prev.lock().unwrap().insert(pid, (t2, idle2, p2));
        Ok(compute_cpu((t1, idle1, p1), (t2, idle2, p2)))
    }

    /// Estimate frames-per-second via `dumpsys gfxinfo <package> framestats`.
    /// Returns `0.0` when no valid completed frames are reported.
    pub async fn fps(&self) -> Result<f64> {
        let out = self
            .device
            .adb()
            .shell(["dumpsys", "gfxinfo", &self.package_name, "framestats"])
            .await?;
        Ok(parse_gfxinfo_fps(&out))
    }

    /// Collect `(total_cpu, idle, process_jiffies)` (`_cpu_rawdata_collect`).
    async fn cpu_raw(&self, pid: i32) -> Result<(i64, i64, i64)> {
        let stat = self.device.adb().shell(["cat", "/proc/stat"]).await?;
        let first = stat.lines().next().unwrap_or("");
        let ds: Vec<i64> = first
            .split_whitespace()
            .skip(1)
            .filter_map(|s| s.parse().ok())
            .collect();
        let total: i64 = ds.iter().sum();
        let idle = ds.get(3).copied().unwrap_or(0);

        let proc = self
            .device
            .adb()
            .shell(["cat", &format!("/proc/{pid}/stat")])
            .await?;
        let pjiff = proc
            .rsplit_once(") ")
            .map(|(_, rest)| {
                let v: Vec<i64> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse().ok())
                    .collect();
                // utime (index 11) + stime (index 12) relative to after "comm)".
                v.get(11).copied().unwrap_or(0) + v.get(12).copied().unwrap_or(0)
            })
            .unwrap_or(0);
        Ok((total, idle, pjiff))
    }
}

fn compute_cpu(a: (i64, i64, i64), b: (i64, i64, i64)) -> (f64, f64) {
    let (t1, idle1, p1) = a;
    let (t2, idle2, p2) = b;
    let dt = (t2 - t1) as f64;
    if dt <= 0.0 {
        return (0.0, 0.0);
    }
    let pcpu = if p1 > 0 && p2 > 0 {
        100.0 * (p2 - p1) as f64 / dt
    } else {
        0.0
    };
    let scpu = (100.0 * ((t2 - idle2) - (t1 - idle1)) as f64 / dt).max(0.0);
    ((pcpu * 10.0).round() / 10.0, (scpu * 10.0).round() / 10.0)
}

fn parse_gfxinfo_fps(output: &str) -> f64 {
    let mut in_profile = false;
    let mut total_ms = 0.0f64;
    let mut frames = 0usize;
    for line in output.lines() {
        let t = line.trim();
        if t == "---PROFILEDATA---" {
            in_profile = !in_profile;
            continue;
        }
        if !in_profile || t.starts_with("Flags,") || t.is_empty() {
            continue;
        }
        let cols: Vec<&str> = t.split(',').collect();
        // Android framestats: col 1 = IntendedVsync, col 13 = FrameCompleted (ns).
        if cols.len() >= 14 {
            if let (Ok(start), Ok(end)) = (cols[1].parse::<i64>(), cols[13].parse::<i64>()) {
                if start > 0 && end > start {
                    // Guard against bogus sub-ms deltas without capping 90/120/144+ Hz displays.
                    let dur_ms = (end - start) as f64 / 1_000_000.0;
                    total_ms += dur_ms.max(1.0);
                    frames += 1;
                }
            }
        }
    }
    if frames == 0 || total_ms <= 0.0 {
        return 0.0;
    }
    let fps = (frames as f64 * 1000.0 / total_ms).min(240.0);
    (fps * 10.0).round() / 10.0
}

/// One performance measurement snapshot.
#[derive(Debug, Clone)]
pub struct PerfSample {
    pub timestamp: String,
    pub memory_kb: i64,
    pub pcpu: f64,
    pub scpu: f64,
    pub fps: f64,
}

impl Perf {
    /// Collect a single memory + FPS (+ optional CPU when `pid` is known) snapshot.
    pub async fn sample(&self, pid: Option<i32>) -> Result<PerfSample> {
        let memory_kb = self.memory().await?;
        let (pcpu, scpu) = match pid {
            Some(p) => self.cpu(p).await?,
            None => (0.0, 0.0),
        };
        let fps = self.fps().await?;
        Ok(PerfSample {
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            memory_kb,
            pcpu,
            scpu,
            fps,
        })
    }

    /// Write a self-contained SVG/HTML chart report for `samples` to `path`.
    pub fn write_chart_report(
        &self,
        samples: &[PerfSample],
        path: impl AsRef<std::path::Path>,
    ) -> Result<()> {
        let mem: Vec<f64> = samples
            .iter()
            .map(|s| s.memory_kb as f64 / 1024.0)
            .collect();
        let cpu: Vec<f64> = samples.iter().map(|s| s.pcpu).collect();
        let fps: Vec<f64> = samples.iter().map(|s| s.fps).collect();
        let pkg = escape_html(&self.package_name);
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>Perf Report - {pkg}</title>\
             <style>body{{font-family:sans-serif;max-width:860px;margin:24px auto;padding:0 16px}}\
             section{{margin:20px 0}}</style>\
             <h1>Performance: {pkg} ({} samples)</h1>\
             <section>{}</section><section>{}</section><section>{}</section>",
            samples.len(),
            render_svg_chart("Memory PSS", "MB", &mem, "#2563eb"),
            render_svg_chart("Process CPU", "%", &cpu, "#dc2626"),
            render_svg_chart("FPS", "fps", &fps, "#16a34a"),
        );
        std::fs::write(path, html)?;
        Ok(())
    }
}

/// Render a pure-Rust SVG line chart for `values` (replaces matplotlib charts).
pub fn render_svg_chart(title: &str, unit: &str, values: &[f64], color: &str) -> String {
    let (w, h, pad) = (720.0_f64, 180.0_f64, 28.0_f64);
    let inner_w = w - pad * 2.0;
    let inner_h = h - pad * 2.0;
    let title_esc = escape_html(title);
    let unit_esc = escape_html(unit);
    if values.is_empty() {
        return format!(
            "<svg width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" xmlns=\"http://www.w3.org/2000/svg\">\
             <rect width=\"100%\" height=\"100%\" fill=\"#f8fafc\" stroke=\"#e2e8f0\"/>\
             <text x=\"{pad}\" y=\"22\" font-size=\"14\" fill=\"#0f172a\">{title_esc} ({unit_esc}) — no samples</text></svg>"
        );
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let avg = values.iter().sum::<f64>() / values.len() as f64;
    let span = (max - min).max(1e-6);
    let mut points = String::new();
    for (i, &val) in values.iter().enumerate() {
        let x = if values.len() == 1 {
            pad + inner_w / 2.0
        } else {
            pad + inner_w * (i as f64 / (values.len() - 1) as f64)
        };
        let y = pad + inner_h - ((val - min) / span) * inner_h;
        if !points.is_empty() {
            points.push(' ');
        }
        points.push_str(&format!("{x:.1},{y:.1}"));
    }
    format!(
        "<svg width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" xmlns=\"http://www.w3.org/2000/svg\">\
         <rect width=\"100%\" height=\"100%\" fill=\"#f8fafc\" stroke=\"#e2e8f0\"/>\
         <text x=\"{pad}\" y=\"20\" font-size=\"14\" font-weight=\"600\" fill=\"#0f172a\">{title_esc} ({unit_esc})</text>\
         <text x=\"{}\" y=\"20\" text-anchor=\"end\" font-size=\"12\" fill=\"#475569\">min {min:.1} · avg {avg:.1} · max {max:.1}</text>\
         <polyline fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" points=\"{points}\"/></svg>",
        w - pad
    )
}

impl Device {
    /// A performance sampler for `package_name` (`d.perf`-style).
    pub fn perf(&self, package_name: impl Into<String>) -> Perf {
        Perf::new(self.clone(), package_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gfxinfo_fps_computes_rate() {
        let sample = "\
---PROFILEDATA---
Flags,IntendedVsync,Vsync,OldestInputEvent,NewestInputEvent,HandleInputStart,AnimationStart,PerformTraversalsStart,DrawStart,SyncQueued,SyncStart,IssueDrawCommandsStart,SwapBuffers,FrameCompleted,DequeueBufferDuration,QueueBufferDuration,
0,1000000000,1000000000,0,0,0,0,0,0,0,0,0,0,1016666667,0,0,
0,2000000000,2000000000,0,0,0,0,0,0,0,0,0,0,2016666667,0,0,
0,3000000000,3000000000,0,0,0,0,0,0,0,0,0,0,3033333334,0,0,
---PROFILEDATA---
";
        let fps = parse_gfxinfo_fps(sample);
        assert!(fps > 40.0 && fps <= 60.0, "unexpected fps {fps}");
        assert_eq!(parse_gfxinfo_fps("no profile data"), 0.0);
    }

    #[test]
    fn parse_gfxinfo_fps_supports_120hz_and_compute_cpu_handles_zero_dt() {
        let sample_120 = "\
---PROFILEDATA---
Flags,IntendedVsync,Vsync,OldestInputEvent,NewestInputEvent,HandleInputStart,AnimationStart,PerformTraversalsStart,DrawStart,SyncQueued,SyncStart,IssueDrawCommandsStart,SwapBuffers,FrameCompleted,DequeueBufferDuration,QueueBufferDuration,
0,1000000000,1000000000,0,0,0,0,0,0,0,0,0,0,1008333333,0,0,
0,2000000000,2000000000,0,0,0,0,0,0,0,0,0,0,2008333333,0,0,
---PROFILEDATA---
";
        let fps = parse_gfxinfo_fps(sample_120);
        assert!((fps - 120.0).abs() < 0.5, "expected ~120fps, got {fps}");
        assert_eq!(compute_cpu((100, 50, 10), (100, 50, 10)), (0.0, 0.0));
        assert_eq!(compute_cpu((100, 50, 10), (200, 100, 35)), (25.0, 50.0));
    }

    #[test]
    fn render_svg_chart_handles_empty_single_and_series() {
        assert!(render_svg_chart("FPS", "fps", &[], "#000").contains("no samples"));
        let one = render_svg_chart("Mem", "MB", &[100.0], "#00f");
        assert!(one.contains("<polyline"));
        let many = render_svg_chart("CPU", "%", &[10.0, 25.0, 40.0], "#f00");
        assert!(many.contains("min 10.0"));
        assert!(many.contains("max 40.0"));
    }
}
