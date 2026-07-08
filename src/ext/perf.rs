//! Performance sampling. Port of `uiautomator2/ext/perf` (shell-parsing subset:
//! memory PSS + CPU%). Chart rendering is deferred.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::Mutex;

use regex::Regex;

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
            .split(") ")
            .nth(1)
            .map(|rest| {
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

impl Device {
    /// A performance sampler for `package_name` (`d.perf`-style).
    pub fn perf(&self, package_name: impl Into<String>) -> Perf {
        Perf::new(self.clone(), package_name)
    }
}
