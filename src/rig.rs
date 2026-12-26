//! Màn số trên vỏ DeepCool CH270, đèn bo mạch GIGABYTE (chip ITE 5711) và đèn card.
//!
//! Đèn chỉ dùng lệnh đổi hiệu ứng tạm thời. Các lệnh ghi bộ nhớ của chip đèn
//! (0x33 hiệu chỉnh, 0x47, 0x5E lưu) cố ý không có ở đây.

use crate::{gpu_light::{igame, GpuLight}, model::{CaseScreen, Lights, Zone}, sensors::Stats};
use hidapi::{HidApi, HidDevice};
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Default, PartialEq, Debug)]
pub struct Part {
    /// off | missing | busy | ok | error
    pub state: String,
    pub error: String,
}
#[derive(Serialize, Clone, Default, PartialEq, Debug)]
pub struct RigStatus {
    pub case: Part,
    pub lights: Part,
    pub gpu: Part,
    pub igame: bool,
    pub igame_auto: bool,
    /// Luật đang giảm hoặc tắt đèn: "" | night | away
    pub rule: String,
}
fn part(state: &str, error: impl ToString) -> Part {
    Part { state: state.into(), error: error.to_string() }
}

/* ---- màn vỏ ---- */

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page { Off, Cpu, Gpu }

/// Khung 64 byte: tiêu đề, số CPU, số GPU, ô nguồn bỏ trống, tổng kiểm.
fn case_frame(page: Page, s: &Stats, fahrenheit: bool) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[..6].copy_from_slice(&[0x10, 0x68, 1, 6, 0x23, 1]);
    if page != Page::Off {
        b[6] = if page == Page::Cpu { 2 } else { 4 };
        b[9] = fahrenheit as u8;
        let g = |k: &str| s.get(k).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
        let temp = |k: &str| { let t = g(k); if fahrenheit && t > 0.0 { t * 1.8 + 32.0 } else { t }.round() };
        for (at, who) in [(7, "cpu"), (19, "gpu")] {
            // Khối CPU có thêm byte đơn vị sau công suất.
            let t = if who == "cpu" { at + 3 } else { at + 2 };
            b[at..at + 2].copy_from_slice(&(g(&format!("{who}.power")).round() as u16).to_be_bytes());
            b[t..t + 4].copy_from_slice(&temp(&format!("{who}.temp")).to_be_bytes());
            b[t + 4] = g(&format!("{who}.load")).round().min(100.0) as u8;
            b[t + 5..t + 7].copy_from_slice(&(g(&format!("{who}.clock")).round() as u16).to_be_bytes());
        }
    }
    b[40] = b[1..40].iter().fold(0u8, |a, v| a.wrapping_add(*v));
    b[41] = 0x16;
    b
}

/// Trang cần hiện: ưu tiên bên đang nóng, rồi tới lựa chọn của người dùng.
fn page(c: &CaseScreen, s: &Stats, alert: Option<&str>, secs: u64) -> Page {
    match (alert, c.mode.as_str()) {
        (Some("GPU"), _) | (None, "gpu") => Page::Gpu,
        (Some(_), _) | (None, "cpu") => Page::Cpu,
        // Chưa đọc được nhiệt độ CPU thì trang CPU chỉ toàn số 0.
        _ if s.get("cpu.temp").is_none() => Page::Gpu,
        _ if (secs / c.seconds.max(2) as u64) % 2 == 0 => Page::Cpu,
        _ => Page::Gpu,
    }
}

/* ---- đèn ---- */

/// (tên trong cài đặt, số thứ tự vùng của chip)
pub const ZONES: [(&str, u8); 6] = [("argb1", 5), ("argb2", 6), ("argb3", 7), ("rgb", 4), ("chipset", 2), ("io", 9)];

fn rgb(hex: &str) -> [u8; 3] {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xFFFFFF);
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

/// Xanh khi mát, vàng khi ấm, đỏ khi nóng.
fn heat_color(t: f32) -> [u8; 3] {
    const STOPS: [(f32, [f32; 3]); 4] = [(40.0, [0.0, 140.0, 255.0]), (60.0, [0.0, 255.0, 120.0]), (75.0, [255.0, 150.0, 0.0]), (88.0, [255.0, 0.0, 0.0])];
    let i = STOPS.iter().rposition(|s| t >= s.0).unwrap_or(0).min(2);
    let ((a, x), (b, y)) = (STOPS[i], STOPS[i + 1]);
    let k = ((t - a) / (b - a)).clamp(0.0, 1.0);
    std::array::from_fn(|n| (x[n] + (y[n] - x[n]) * k).round() as u8)
}

/// Màu một vùng sẽ hiện.
fn color(z: &Zone, heat: [u8; 3]) -> [u8; 3] {
    match z.mode.as_str() { "off" => [0; 3], "heat" => heat, _ => rgb(&z.color) }
}

fn zone_frame(led: u8, z: &Zone, heat: [u8; 3]) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0] = 0xCC;
    b[1] = if led < 8 { 0x20 + led } else { 0x90 + led - 8 };
    b[2..6].copy_from_slice(&(1u32 << led).to_le_bytes());
    let [r, g, bl] = color(z, heat);
    // 0 = chậm nhất trong cài đặt; chip hiểu số lớn là chậm.
    let slow = 9 - z.speed.min(9) as u16;
    let (kind, p, params): (u8, [u16; 3], [u8; 2]) = match z.mode.as_str() {
        "breathe" => { let t = if slow <= 6 { 400 + slow * 100 } else { 1000 + (slow - 6) * 200 }; (2, [t, t, 200], [0, 0]) }
        "cycle" => { let t = slow * 100 + 300; (4, [t, t - 200, 0], [7, 0]) }
        "wave" => { let s = slow + 1; (6, [(s * s + s + 10) * 5 / 2, 0, 0], [7, 1]) }
        _ => (1, [0; 3], [0, 0]),
    };
    b[11] = kind;
    b[12] = if z.mode == "off" { 0 } else { (z.brightness.min(100) * 255 / 100) as u8 };
    b[14..17].copy_from_slice(&[bl, g, r]);
    for (i, v) in p.iter().enumerate() {
        b[22 + i * 2..24 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    b[30..32].copy_from_slice(&params);
    b
}

fn cc(d: &HidDevice, a: u8, b: u8, c: u8) -> Result<(), String> {
    let mut v = [0u8; 64];
    v[..4].copy_from_slice(&[0xCC, a, b, c]);
    d.send_feature_report(&v).map_err(|e| e.to_string())
}

fn lights_open(api: &HidApi) -> Result<Option<HidDevice>, String> {
    let Some(i) = api.device_list().find(|d| d.vendor_id() == 0x048D && d.product_id() == 0x5711 && d.usage_page() == 0xFF89 && d.usage() == 0xCC) else { return Ok(None) };
    let d = i.open_device(api).map_err(|e| e.to_string())?;
    cc(&d, 0x60, 0, 0)?;
    let mut info = [0u8; 64];
    info[0] = 0xCC;
    let n = d.get_feature_report(&mut info).map_err(|e| e.to_string())?;
    if n < 40 || info[0] != 0xCC {
        return Err("Chip đèn trả lời lạ".into());
    }
    if info[11] & 2 != 0 {
        cc(&d, 0x48, 0, 0)?; // thôi chế độ Dynamic Lighting của Windows
    }
    cc(&d, 0x31, 0, 0)?; // tắt nháy theo nhạc
    cc(&d, 0x32, 0, 0)?; // các cổng ARGB dùng hiệu ứng có sẵn của chip
    Ok(Some(d))
}

fn lights_send(d: &HidDevice, l: &Lights, heat: [u8; 3]) -> Result<(), String> {
    for (name, led) in ZONES {
        d.send_feature_report(&zone_frame(led, l.zone(name), heat)).map_err(|e| e.to_string())?;
    }
    cc(d, 0x28, 0xFF, 0x07)
}

/* ---- vòng lặp ---- */

pub struct Rig {
    api: Option<HidApi>,
    case: Option<HidDevice>,
    lights: Option<HidDevice>,
    sent: Option<(Lights, [u8; 3])>,
    gpu: Option<GpuLight>,
    gpu_sent: Option<(Zone, [u8; 3])>,
    gpu_scan: Option<Instant>,
    igame: Option<Instant>,
    start: Instant,
    last: Instant,
    scan: Option<Instant>,
    on: (bool, bool),
    pub status: RigStatus,
}
impl Rig {
    pub fn new() -> Self {
        let now = Instant::now();
        Self { api: None, case: None, lights: None, sent: None, gpu: None, gpu_sent: None, gpu_scan: None, igame: None, start: now, last: now, scan: None, on: (false, false), status: Default::default() }
    }

    /// Gọi mỗi giây.
    pub fn step(&mut self, case: &CaseScreen, lights: &Lights, s: &Stats, fahrenheit: bool, alert: Option<&str>) {
        // Khoảng trống dài nghĩa là máy vừa ngủ dậy: thiết bị đã quên trạng thái cũ.
        if self.last.elapsed() > Duration::from_secs(8) {
            self.lights = None;
            self.case = None;
            self.scan = None;
            self.gpu = None;
            self.gpu_scan = None;
        }
        self.last = Instant::now();
        // Vừa bật thì tìm ngay, không đợi lượt quét sau.
        if self.on != (case.enabled, lights.enabled) {
            self.on = (case.enabled, lights.enabled);
            self.scan = None;
            self.gpu_scan = None;
        }
        let need = (case.enabled && self.case.is_none()) || (lights.enabled && self.lights.is_none());
        let scan = need && self.scan.is_none_or(|t| t.elapsed() > Duration::from_secs(4));
        if scan {
            self.scan = Some(Instant::now());
            match &mut self.api {
                Some(a) => { let _ = a.refresh_devices(); }
                None => self.api = HidApi::new().ok(),
            }
        }

        if !case.enabled {
            self.case_off();
            self.status.case = part("off", "");
        } else {
            if let (true, None, Some(api)) = (scan, &self.case, &self.api) {
                match api.device_list().find(|d| d.vendor_id() == 0x3633 && d.product_id() == 0x0016) {
                    None => self.status.case = part("missing", ""),
                    Some(i) => match i.open_device(api) {
                        Ok(d) => self.case = Some(d),
                        Err(e) => self.status.case = part("error", e),
                    },
                }
            }
            if let Some(d) = &self.case {
                let p = page(case, s, alert, self.start.elapsed().as_secs());
                match d.write(&case_frame(p, s, fahrenheit)) {
                    Ok(_) => self.status.case = part("ok", ""),
                    Err(e) => { self.status.case = part("error", e); self.case = None; }
                }
            }
        }

        if !lights.enabled {
            self.lights = None;
            self.sent = None;
            self.gpu = None;
            self.status.lights = part("off", "");
            self.status.gpu = part("off", "");
            return;
        }
        if let (true, None, Some(api)) = (scan, &self.lights, &self.api) {
            self.sent = None;
            match lights_open(api) {
                Ok(None) => self.status.lights = part("missing", ""),
                Ok(d) => self.lights = d,
                Err(e) => self.status.lights = part("error", e),
            }
        }
        let t = ["cpu.temp", "gpu.temp"].iter().filter_map(|k| s.get(k)).fold(0.0, f32::max);
        // Làm tròn 2 độ để không gửi lệnh mỗi giây.
        let heat = if lights.uses_heat() { heat_color((t / 2.0).round() * 2.0) } else { [0; 3] };
        if let Some(d) = &self.lights {
            let want = (lights.clone(), heat);
            if self.sent.as_ref() != Some(&want) {
                match lights_send(d, lights, heat) {
                    Ok(()) => { self.sent = Some(want); self.status.lights = part("ok", ""); }
                    Err(e) => { self.status.lights = part("error", e); self.lights = None; }
                }
            }
        }
        self.step_gpu(lights.zone("gpu"), heat);
    }

    fn step_gpu(&mut self, z: &Zone, heat: [u8; 3]) {
        if self.igame.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.igame = Some(Instant::now());
            (self.status.igame, self.status.igame_auto) = igame();
        }
        if self.status.igame {
            // Gửi cũng bị ghi đè ngay; khi iGame dừng thì tìm và gửi lại từ đầu.
            self.gpu = None;
            self.gpu_scan = None;
            self.status.gpu = part("busy", "");
            return;
        }
        if self.gpu.is_none() && self.gpu_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
            self.gpu_scan = Some(Instant::now());
            self.gpu_sent = None;
            match GpuLight::open() {
                Ok(None) => self.status.gpu = part("missing", ""),
                Ok(g) => self.gpu = g,
                Err(e) => self.status.gpu = part("error", e),
            }
        }
        let want = (z.clone(), color(z, heat));
        if let (Some(g), false) = (&self.gpu, self.gpu_sent.as_ref() == Some(&want)) {
            match g.set(z, want.1) {
                Ok(()) => { self.gpu_sent = Some(want); self.status.gpu = part("ok", ""); }
                Err(e) => { self.status.gpu = part("error", e); self.gpu = None; }
            }
        }
    }

    /// Tắt số trên vỏ, nếu không nó sẽ đứng mãi ở giá trị cuối.
    pub fn case_off(&mut self) {
        if let Some(d) = self.case.take() {
            let _ = d.write(&case_frame(Page::Off, &Stats::default(), false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(v: &[(&str, f32)]) -> Stats {
        let mut s = Stats::default();
        s.now = v.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        s
    }

    #[test]
    fn case_frames() {
        let off = case_frame(Page::Off, &Stats::default(), false);
        assert_eq!((off[40], off[41]), (0x93, 0x16)); // tổng kiểm đo được từ app gốc
        let s = stats(&[("cpu.temp", 65.0), ("cpu.power", 88.0), ("cpu.load", 42.4), ("cpu.clock", 4650.0), ("gpu.temp", 54.0), ("gpu.power", 195.0), ("gpu.load", 73.0), ("gpu.clock", 2520.0)]);
        let b = case_frame(Page::Cpu, &s, false);
        assert_eq!(b[6..19], [2, 0, 88, 0, 0x42, 0x82, 0, 0, 42, 0x12, 0x2A, 0, 0]);
        assert_eq!(b[19..28], [0, 195, 0x42, 0x58, 0, 0, 73, 0x09, 0xD8]);
        assert_eq!(b[40], b[1..40].iter().fold(0u8, |a, v| a.wrapping_add(*v)));
        assert_eq!(case_frame(Page::Gpu, &s, true)[6], 4);
        assert_eq!(case_frame(Page::Gpu, &s, true)[10..14], 149f32.to_be_bytes());
    }

    #[test]
    fn case_pages() {
        let c = CaseScreen { enabled: true, mode: "auto".into(), seconds: 5 };
        let (none, some) = (Stats::default(), stats(&[("cpu.temp", 50.0)]));
        assert_eq!(page(&c, &none, None, 0), Page::Gpu);
        assert_eq!((page(&c, &some, None, 4), page(&c, &some, None, 5)), (Page::Cpu, Page::Gpu));
        assert_eq!(page(&c, &some, Some("GPU"), 0), Page::Gpu);
    }

    #[test]
    fn light_frames() {
        let z = Zone { mode: "solid".into(), color: "#112233".into(), brightness: 100, speed: 5 };
        let b = zone_frame(5, &z, [0; 3]);
        assert_eq!(b[..6], [0xCC, 0x25, 0x20, 0, 0, 0]);
        assert_eq!(b[11..18], [1, 255, 0, 0x33, 0x22, 0x11, 0]);
        let b = zone_frame(9, &Zone { mode: "breathe".into(), ..z.clone() }, [0; 3]);
        assert_eq!(b[..6], [0xCC, 0x91, 0, 2, 0, 0]);
        assert_eq!(b[22..28], [0x20, 3, 0x20, 3, 200, 0]);
        assert_eq!(zone_frame(2, &Zone { mode: "off".into(), ..z }, [9; 3])[12..17], [0; 5]);
        // Không vùng nào được trùng mã lệnh ghi bộ nhớ của chip.
        assert!(ZONES.iter().all(|(_, n)| ![0x33, 0x47, 0x5E].contains(&zone_frame(*n, &Zone::default(), [0; 3])[1])));
    }

    #[test]
    fn heat_goes_blue_to_red() {
        assert_eq!(heat_color(20.0), [0, 140, 255]);
        assert_eq!(heat_color(60.0), [0, 255, 120]);
        assert_eq!(heat_color(100.0), [255, 0, 0]);
    }
}
