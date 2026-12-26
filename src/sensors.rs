//! Số liệu máy: sysinfo + NVML chạy thẳng trong app; nhiệt độ, công suất, xung
//! CPU đến từ dịch vụ ở `cpu.rs`, hoặc dùng ké app gốc nếu nó đang chạy.

use serde_json::Value;
use std::{collections::{BTreeMap, VecDeque}, fs, path::PathBuf, time::{Duration, Instant}};

pub const VENDOR_ROOT: &str = r"C:\Program Files\Jungle Leopard Display\resources";
const HISTORY: usize = 90;

#[derive(Default, Clone)]
pub struct Stats {
    pub now: BTreeMap<String, f32>,
    pub history: BTreeMap<String, VecDeque<f32>>,
    pub bridge: bool,
}
impl Stats {
    pub fn get(&self, k: &str) -> Option<f32> {
        self.now.get(k).copied()
    }
    pub fn push(&mut self, next: BTreeMap<String, f32>, bridge: bool) {
        for (k, v) in &next {
            let h = self.history.entry(k.clone()).or_default();
            h.push_back(*v);
            if h.len() > HISTORY {
                h.pop_front();
            }
        }
        self.now = next;
        self.bridge = bridge;
    }
}

impl Stats {
    /// Số liệu mẫu cho ảnh thu nhỏ, để theme nào cũng trông đầy đủ.
    pub fn sample() -> Self {
        let mut s = Self::default();
        let base = [("cpu.temp", 58.0, 8.0), ("cpu.load", 34.0, 22.0), ("cpu.clock", 5200.0, 200.0), ("cpu.power", 92.0, 30.0), ("cpu.fan", 1450.0, 80.0), ("gpu.temp", 61.0, 6.0), ("gpu.load", 72.0, 18.0), ("gpu.clock", 2600.0, 90.0), ("gpu.power", 210.0, 30.0), ("gpu.fan", 1300.0, 60.0), ("gpu.vram", 48.0, 4.0), ("ram.load", 63.0, 3.0), ("ram.used", 20.4, 0.6), ("disk.load", 53.0, 0.0), ("net.down", 12.4, 9.0), ("net.up", 1.8, 1.0)];
        for i in 0..60 {
            let t = i as f32;
            s.push(base.iter().map(|(k, v, a)| (k.to_string(), v + a * ((t * 0.31).sin() * 0.6 + (t * 0.83 + v).sin() * 0.4))).collect(), true);
        }
        s
    }
}

/// File chia sẻ: LE32 độ dài + JSON. Chỉ tin khi `systemTime` còn thay đổi.
struct Bridge {
    path: PathBuf,
    stamp: String,
    changed: Option<Instant>,
}
impl Bridge {
    fn new(name: &str) -> Self {
        Self { path: std::env::temp_dir().join(format!("{name}.bin")), stamp: String::new(), changed: None }
    }
    fn read(&mut self) -> Option<Value> {
        let b = fs::read(&self.path).ok()?;
        let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
        let j: Value = serde_json::from_slice(b.get(4..4usize.checked_add(n)?)?).ok()?;
        let t = j["systemTime"].as_str()?.to_string();
        if t != self.stamp {
            // Lần đọc đầu chưa biết dữ liệu mới hay cũ, phải thấy nó đổi.
            self.changed = (!self.stamp.is_empty()).then(Instant::now);
            self.stamp = t;
        }
        self.changed.is_some_and(|c| c.elapsed() < Duration::from_secs(8)).then_some(j)
    }
}

fn pick(j: &Value, group: &str, list: &str, suffix: &str) -> Option<f32> {
    j[group][format!("{list}_list")].as_array()?.iter()
        .find(|s| s["sensorname"].as_str().is_some_and(|n| n.ends_with(suffix)))
        .and_then(|s| s["value"].as_f64()).map(|v| v as f32)
}
fn first(j: &Value, group: &str, list: &str) -> Option<f32> {
    j[group][format!("{list}_list")].as_array()?.iter().filter_map(|s| s["value"].as_f64()).find(|v| *v > 0.0).map(|v| v as f32)
}

fn merge(j: &Value, m: &mut BTreeMap<String, f32>) {
    let mut set = |k: &str, v: Option<f32>| {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            m.insert(k.into(), v);
        }
    };
    set("cpu.temp", pick(j, "cpuLayout", "temperature", ": CPU Package").or_else(|| first(j, "cpuLayout", "temperature")));
    set("cpu.power", pick(j, "cpuLayout", "powerDraw", ": CPU Package Power"));
    set("cpu.clock", first(j, "cpuLayout", "currentRefreshRate"));
    set("cpu.fan", first(j, "cpuLayout", "fanSpeed"));
}

pub struct Reader {
    sys: Option<sysinfo::System>,
    disks: Option<sysinfo::Disks>,
    nets: Option<sysinfo::Networks>,
    nvml: Option<nvml_wrapper::Nvml>,
    cpu: crate::cpu::Client,
    bridge: Bridge,
    last: Instant,
}
impl Reader {
    pub fn new() -> Self {
        Self {
            sys: sysinfo::System::new_all().ok(),
            disks: sysinfo::Disks::new_with_refreshed_list().ok(),
            nets: sysinfo::Networks::new_with_refreshed_list().ok(),
            nvml: nvml_wrapper::Nvml::init().ok(),
            cpu: crate::cpu::Client::new(),
            bridge: Bridge::new("Jungle_Leopard_Display"),
            last: Instant::now(),
        }
    }

    pub fn read(&mut self) -> (BTreeMap<String, f32>, bool) {
        const GB: f32 = 1_073_741_824.0;
        let mut m = BTreeMap::new();
        let dt = self.last.elapsed().as_secs_f32().max(0.2);
        self.last = Instant::now();
        if let Some(s) = &mut self.sys {
            s.refresh_cpu_all();
            s.refresh_memory();
            m.insert("cpu.load".into(), s.global_cpu_usage());
            if let Some(c) = s.cpus().first() {
                m.insert("cpu.clock".into(), c.frequency() as f32);
            }
            m.insert("ram.used".into(), s.used_memory() as f32 / GB);
            m.insert("ram.load".into(), s.used_memory() as f32 * 100.0 / s.total_memory().max(1) as f32);
        }
        if let Some(d) = &mut self.disks {
            d.refresh(true);
            if let Some(c) = d.iter().find(|d| d.mount_point().starts_with("C:\\")) {
                let t = c.total_space().max(1) as f32;
                m.insert("disk.load".into(), 100.0 * (1.0 - c.available_space() as f32 / t));
            }
        }
        if let Some(n) = &mut self.nets {
            n.refresh(true);
            let (mut rx, mut tx) = (0u64, 0u64);
            for (_, d) in n.iter() {
                // Một luồng dữ liệu có thể hiện trên nhiều card ảo: lấy card lớn nhất.
                rx = rx.max(d.received());
                tx = tx.max(d.transmitted());
            }
            m.insert("net.down".into(), rx as f32 / dt / 1_048_576.0);
            m.insert("net.up".into(), tx as f32 / dt / 1_048_576.0);
        }
        if let Some(d) = self.nvml.as_ref().and_then(|n| n.device_by_index(0).ok()) {
            use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
            let mut set = |k: &str, v: Option<f32>| {
                if let Some(v) = v {
                    m.insert(k.into(), v);
                }
            };
            set("gpu.temp", d.temperature(TemperatureSensor::Gpu).ok().map(|v| v as f32));
            set("gpu.load", d.utilization_rates().ok().map(|v| v.gpu as f32));
            set("gpu.clock", d.clock_info(Clock::Graphics).ok().map(|v| v as f32));
            set("gpu.power", d.power_usage().ok().map(|v| v as f32 / 1000.0));
            set("gpu.fan", d.fan_speed_rpm(0).ok().map(|v| v as f32));
            set("gpu.vram", d.memory_info().ok().map(|v| v.used as f32 * 100.0 / v.total.max(1) as f32));
        }
        if let Some(c) = self.cpu.read() {
            m.insert("cpu.temp".into(), c.temp);
            m.insert("cpu.power".into(), c.power);
            if c.rpm[0] > 0 {
                m.insert("cpu.fan".into(), c.rpm[0] as f32);
            }
            if c.clock > 0.0 {
                m.insert("cpu.clock".into(), c.clock);
            }
            return (m, true);
        }
        let old = self.bridge.read();
        if let Some(j) = &old {
            merge(j, &mut m);
        }
        (m, old.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_package_not_distance() {
        let j: Value = serde_json::json!({"cpuLayout":{
            "temperature_list":[{"sensorname":"X: DTS : P-core 0","value":52},{"sensorname":"X: DTS : P-core 0 Distance to TjMAX","value":39},{"sensorname":"X: Enhanced : CPU Package","value":69}],
            "powerDraw_list":[{"sensorname":"X: Enhanced : CPU Package Power","value":160.9}]}});
        let mut m = BTreeMap::new();
        merge(&j, &mut m);
        assert_eq!(m["cpu.temp"], 69.0);
        assert_eq!(m["cpu.power"], 160.9);
        assert!(!m.contains_key("cpu.fan"));
    }
}
