//! Ép xung card và quạt vỏ. Mã ở đây chạy trong dịch vụ, tách khỏi app: app chỉ
//! gửi mong muốn, dịch vụ tự kẹp giới hạn và tự trả về khi có chuyện.
//!
//! Luật an toàn:
//! - App ngừng gửi nhịp: card và quạt về mặc định.
//! - Tăng xung mà không được xác nhận trong 20 giây: về mức trước đó.
//! - Máy treo khi đang ép xung: lần sau không tự áp lại.
//! - Quạt: không bao giờ đụng kênh CPU, không chạy dưới 40%, trả đúng giá trị gốc.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf, time::{Duration, Instant}};

const TRIAL: Duration = Duration::from_secs(20);
/// Hai nhịp cách nhau hơn mức này nghĩa là máy vừa ngủ dậy.
const SLEPT: Duration = Duration::from_secs(8);
/// Mã dành cho mức đã xác nhận từ phiên trước.
pub const RESTORED: u32 = 1;

/// Mức của card; `power` tính bằng W, `fan` 0 là tự động.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Level {
    pub power: u32,
    pub core: i32,
    pub mem: i32,
    pub fan: u32,
}
impl Level {
    /// Chỉ tăng xung mới có thể làm máy treo.
    pub fn risky(&self) -> bool {
        self.core > 0 || self.mem > 0
    }
    fn clamp(self, power: (u32, u32, u32)) -> Self {
        Self {
            power: if self.power == 0 { power.2 } else { self.power.clamp(power.0, power.1) },
            core: self.core.clamp(-300, 300),
            mem: self.mem.clamp(-1000, 2000),
            fan: if self.fan == 0 { 0 } else { self.fan.clamp(30, 100) },
        }
    }
}

/// Mong muốn của app, nằm trong vùng nhớ chung.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Order {
    pub magic: u32,
    pub beat: u32,
    pub gpu_on: u32,
    pub gpu_id: u32,
    /// Bằng `gpu_id` khi người dùng đã bấm giữ.
    pub gpu_keep: u32,
    pub gpu: Level,
    /// Bit i là kênh i của chip quạt.
    pub fans: u32,
    /// % ở 40, 60, 75, 88 độ.
    pub curve: [u32; 4],
    pub sum: u32,
}
impl Order {
    pub const MAGIC: u32 = 0x4C50_4F31;
    fn total(&self) -> u32 {
        [self.magic, self.beat, self.gpu_on, self.gpu_id, self.gpu_keep, self.gpu.power, self.gpu.core as u32, self.gpu.mem as u32, self.gpu.fan, self.fans]
            .iter().chain(&self.curve).fold(7u32, |a, v| a.wrapping_mul(31).wrapping_add(*v))
    }
    pub fn sealed(mut self) -> Self {
        self.magic = Self::MAGIC;
        self.sum = self.total();
        self
    }
    /// Loại khung đang ghi dở.
    pub fn valid(&self) -> bool {
        self.magic == Self::MAGIC && self.sum == self.total()
    }
}

/* ---- card ---- */

pub mod gpu_state {
    pub const NONE: u32 = 0;
    pub const STOCK: u32 = 1;
    pub const APPLIED: u32 = 2;
    pub const TRIAL: u32 = 3;
    pub const REVERTED: u32 = 4;
    pub const CRASHED: u32 = 5;
    pub const ERROR: u32 = 6;
    /// Driver hoặc app khác đã xoá mức đang áp.
    pub const LOST: u32 = 7;
}
use gpu_state::*;

pub trait Card {
    /// (thấp nhất, cao nhất, mặc định) W
    fn power(&self) -> (u32, u32, u32);
    fn apply(&mut self, l: Level) -> Result<(), String>;
    fn read(&self) -> Option<Level>;
    fn temp(&self) -> Option<u32>;
}

pub struct Tuner<C> {
    pub card: C,
    pub state: u32,
    pub id: u32,
    now: Option<Level>,
    good: Option<Level>,
    trial: Option<Instant>,
    rejected: u32,
    crashed: bool,
    hot: bool,
    mark: PathBuf,
    last: Instant,
    checks: u32,
}
impl<C: Card> Tuner<C> {
    /// Dấu còn sót nghĩa là lần trước không kết thúc gọn khi đang ép xung.
    pub fn new(card: C, mark: PathBuf, now: Instant) -> Self {
        let left = fs::read_to_string(&mark);
        let crashed = left.as_deref().is_ok_and(|s| s != MILD);
        let mut t = Self { card, state: STOCK, id: 0, now: None, good: None, trial: None, rejected: 0, crashed, hot: false, mark, last: now, checks: 0 };
        if left.is_ok() {
            let s = t.stock();
            let ok = t.card.apply(s).is_ok();
            if ok && !crashed {
                let _ = fs::remove_file(&t.mark);
            }
        }
        t
    }
    fn stock(&self) -> Level {
        Level::default().clamp(self.card.power())
    }
    pub fn level(&self) -> Level {
        self.now.unwrap_or_else(|| self.stock())
    }
    pub fn trial_left(&self, now: Instant) -> u32 {
        self.trial.map_or(0, |t| TRIAL.saturating_sub(now - t).as_secs_f32().ceil() as u32)
    }
    fn write(&mut self, l: Level) -> Result<(), String> {
        // Không ghi được dấu thì không đổi: sau khi chết ngang sẽ không ai biết.
        fs::write(&self.mark, if l.risky() { "oc" } else { MILD }).map_err(|e| e.to_string())?;
        let mut out = l;
        if self.hot {
            out.fan = 0;
        }
        self.card.apply(out)?;
        self.now = Some(l);
        Ok(())
    }
    /// Dịch vụ dừng: chỉ trả về khi chính nó đã đổi, để không xoá mức của app khác.
    pub fn close(&mut self) {
        if self.now.is_some() {
            self.reset();
        }
    }
    fn reset(&mut self) {
        let s = self.stock();
        let _ = self.card.apply(s);
        let _ = fs::remove_file(&self.mark);
        (self.now, self.good, self.trial) = (None, None, None);
    }
    /// Về mức đã xác nhận gần nhất, không được thì về mặc định.
    fn fall_back(&mut self, state: u32) {
        self.rejected = self.id;
        self.trial = None;
        let good = self.good.filter(|_| state == REVERTED);
        if !good.is_some_and(|g| self.write(g).is_ok()) {
            self.reset();
        }
        self.state = state;
    }

    pub fn step(&mut self, order: Option<&Order>, now: Instant) {
        let slept = now - self.last > SLEPT;
        self.last = now;
        let Some(o) = order.filter(|o| o.gpu_on != 0) else {
            if self.now.is_some() {
                self.reset();
            }
            if !matches!(self.state, REVERTED | CRASHED | ERROR | LOST) || order.is_none() {
                self.state = STOCK;
            }
            (self.id, self.rejected) = (0, 0);
            return;
        };
        if self.crashed && o.gpu_id == RESTORED && o.gpu.risky() {
            (self.id, self.state) = (o.gpu_id, CRASHED);
            return;
        }
        if o.gpu_id == self.rejected {
            return;
        }
        let want = o.gpu.clamp(self.card.power());
        let kept = o.gpu_keep == o.gpu_id;
        if o.gpu_id != self.id || self.now != Some(want) {
            let same = self.now == Some(want) && self.trial.is_none();
            self.id = o.gpu_id;
            self.rejected = 0;
            self.crashed = false;
            if !same {
                if self.write(want).is_err() {
                    return self.fall_back(ERROR);
                }
                self.trial = (want.risky() && !kept).then_some(now);
            }
        }
        if let Some(t) = self.trial {
            if kept {
                self.trial = None;
            } else if now - t >= TRIAL {
                return self.fall_back(REVERTED);
            } else {
                self.state = TRIAL_STATE;
                return self.cool(want);
            }
        }
        self.good = Some(want);
        self.state = APPLIED;
        self.checks += 1;
        if slept {
            if self.write(want).is_err() {
                return self.fall_back(ERROR);
            }
        } else if self.checks % 5 == 0 && self.card.read().is_some_and(|r| (r.power, r.core, r.mem) != (want.power, want.core, want.mem)) {
            // Thường là driver vừa treo và khởi động lại: áp lại sẽ treo tiếp.
            return self.fall_back(LOST);
        }
        self.cool(want);
    }

    /// Quạt cố định mà card vẫn nóng thì trả quạt cho card tự lo.
    fn cool(&mut self, want: Level) {
        let Some(t) = self.card.temp() else { return };
        let hot = if self.hot { t >= 76 } else { t >= 84 };
        if want.fan != 0 && hot != self.hot {
            self.hot = hot;
            let _ = self.write(want);
        }
    }
}
/// Nội dung dấu khi mức đang áp không tăng xung.
const MILD: &str = "nhẹ";
const TRIAL_STATE: u32 = gpu_state::TRIAL;

pub struct Nvidia<'a>(pub nvml_wrapper::Device<'a>);
impl Card for Nvidia<'_> {
    fn power(&self) -> (u32, u32, u32) {
        let d = self.0.power_management_limit_default().unwrap_or(0) / 1000;
        self.0.power_management_limit_constraints().map_or((d, d, d), |c| (c.min_limit / 1000, c.max_limit / 1000, d))
    }
    fn apply(&mut self, l: Level) -> Result<(), String> {
        use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState};
        let e = |x: nvml_wrapper::error::NvmlError| x.to_string();
        // Làm hết mọi phần rồi mới báo lỗi, để việc trả về không dừng nửa chừng.
        let mut r = vec![
            self.0.set_power_management_limit(l.power * 1000).map_err(e),
            self.0.set_clock_offset(Clock::Graphics, PerformanceState::Zero, l.core).map_err(e),
            self.0.set_clock_offset(Clock::Memory, PerformanceState::Zero, l.mem).map_err(e),
        ];
        for i in 0..self.0.num_fans().unwrap_or(0) {
            r.push(if l.fan == 0 { self.0.set_default_fan_speed(i) } else { self.0.set_fan_speed(i, l.fan) }.map_err(e));
        }
        r.into_iter().collect()
    }
    fn read(&self) -> Option<Level> {
        use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState};
        let c = |k| self.0.clock_offset(k, PerformanceState::Zero).ok().map(|o| o.clock_offset_mhz);
        Some(Level { power: self.0.power_management_limit().ok()? / 1000, core: c(Clock::Graphics)?, mem: c(Clock::Memory)?, fan: 0 })
    }
    fn temp(&self) -> Option<u32> {
        self.0.temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu).ok()
    }
}

/* ---- quạt vỏ ---- */

pub mod fan_state {
    pub const NONE: u32 = 0;
    pub const AUTO: u32 = 1;
    pub const MANUAL: u32 = 2;
    /// Phần mềm khác đang giành chip quạt.
    pub const BUSY: u32 = 3;
    pub const STALLED: u32 = 4;
    pub const NO_TEMP: u32 = 5;
}

/// Kênh quạt vỏ. Kênh 0 (CPU) và 4 (CPU phụ) không bao giờ được thêm vào đây.
pub const CASE_FANS: [usize; 4] = [1, 2, 3, 5];
const CONTROL: [u8; 6] = [0x15, 0x16, 0x17, 0x7F, 0xA7, 0xAF];
const DUTY: [u8; 6] = [0x63, 0x6B, 0x73, 0x7B, 0xA3, 0xAB];
const TACH: [(u8, u8); 6] = [(0x0D, 0x18), (0x0E, 0x19), (0x0F, 0x1A), (0x80, 0x81), (0x82, 0x83), (0x4C, 0x4D)];
const FLOOR: u32 = 40;
const POINTS: [f32; 4] = [40.0, 60.0, 75.0, 88.0];

pub trait Chip {
    fn get(&mut self, reg: u8) -> Option<u8>;
    fn put(&mut self, reg: u8, v: u8) -> bool;
}

pub fn curve(c: &[u32; 4], t: f32) -> u32 {
    if t >= 90.0 {
        return 100;
    }
    let i = POINTS.iter().rposition(|p| t >= *p).unwrap_or(0).min(2);
    let k = ((t - POINTS[i]) / (POINTS[i + 1] - POINTS[i])).clamp(0.0, 1.0);
    let v = c[i] as f32 + (c[i + 1] as f32 - c[i] as f32) * k;
    (v.round() as u32).clamp(FLOOR, 100)
}

struct Held {
    control: u8,
    duty: u8,
    wrote: u8,
    fights: u32,
    still: u32,
}

pub struct Fans<P> {
    pub chip: P,
    pub state: u32,
    pub rpm: [u32; 6],
    pub percent: u32,
    held: BTreeMap<usize, Held>,
    file: PathBuf,
    /// Yêu cầu đã thất bại; chờ người dùng đổi mới thử lại.
    refused: Option<(u32, [u32; 4])>,
    last: Instant,
}
impl<P: Chip> Fans<P> {
    pub fn new(chip: P, file: PathBuf, now: Instant) -> Self {
        let mut f = Self { chip, state: fan_state::AUTO, rpm: [0; 6], percent: 0, held: BTreeMap::new(), file, refused: None, last: now };
        // Dịch vụ từng chết ngang khi đang giữ quạt: trả lại giá trị gốc đã ghi.
        for l in fs::read_to_string(&f.file).unwrap_or_default().lines() {
            let v: Vec<usize> = l.split(' ').filter_map(|x| x.parse().ok()).collect();
            if let [ch, control, duty] = v[..] {
                if CASE_FANS.contains(&ch) && control & 0x80 != 0 {
                    f.held.insert(ch, Held { control: control as u8, duty: duty as u8, wrote: 0, fights: 0, still: 0 });
                }
            }
        }
        f.release();
        f
    }

    pub fn release(&mut self) {
        let mut stuck = BTreeMap::new();
        for (ch, h) in std::mem::take(&mut self.held) {
            let ok = self.chip.put(CONTROL[ch], h.control) && self.chip.put(DUTY[ch], h.duty) && self.chip.get(CONTROL[ch]) == Some(h.control);
            if !ok {
                stuck.insert(ch, h);
            }
        }
        // Chưa trả được thì giữ lại để nhịp sau thử tiếp.
        self.held = stuck;
        self.percent = 0;
        if self.held.is_empty() {
            let _ = fs::remove_file(&self.file);
        }
    }

    pub fn step(&mut self, order: Option<&Order>, temp: Option<f32>, now: Instant) {
        let slept = now - self.last > SLEPT;
        self.last = now;
        for ch in 0..6 {
            let v = self.chip.get(TACH[ch].0).zip(self.chip.get(TACH[ch].1)).map_or(0, |(l, h)| u16::from_le_bytes([l, h]) as u32);
            self.rpm[ch] = if v > 63 && v < 65535 { 675_000 / v } else { 0 };
        }
        let mask = CASE_FANS.iter().fold(0, |a, c| a | 1u32 << c);
        let Some(o) = order.filter(|o| o.fans & mask != 0) else {
            self.release();
            self.refused = None;
            self.state = fan_state::AUTO;
            return;
        };
        if self.refused == Some((o.fans, o.curve)) {
            return self.release();
        }
        self.refused = None;
        let Some(t) = temp else {
            self.release();
            self.state = fan_state::NO_TEMP;
            return;
        };
        // Tăng nhanh, giảm từ từ để tiếng quạt không lên xuống theo từng nhịp.
        let want = curve(&o.curve, t);
        self.percent = if self.percent == 0 || want >= self.percent { want.min(self.percent.max(FLOOR) + 10) } else { self.percent - 1 };
        let duty = (self.percent * 255 / 100) as u8;
        let mut fail = None;
        for ch in CASE_FANS {
            if o.fans >> ch & 1 == 0 {
                if let Some(h) = self.held.remove(&ch) {
                    self.chip.put(CONTROL[ch], h.control);
                    self.chip.put(DUTY[ch], h.duty);
                }
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = self.held.entry(ch) {
                // Cổng không có quạt thì để yên.
                if self.rpm[ch] == 0 {
                    continue;
                }
                let (Some(control), Some(d)) = (self.chip.get(CONTROL[ch]), self.chip.get(DUTY[ch])) else { continue };
                if control & 0x80 == 0 {
                    fail = Some(fan_state::BUSY);
                    break;
                }
                e.insert(Held { control, duty: d, wrote: 0, fights: 0, still: 0 });
                let list: Vec<String> = self.held.iter().map(|(c, h)| format!("{c} {} {}", h.control, h.duty)).collect();
                if fs::write(&self.file, list.join("\n")).is_err() {
                    // Chưa ghi nhớ được giá trị gốc thì không đụng vào quạt.
                    self.held.remove(&ch);
                    continue;
                }
            }
            let h = self.held.get_mut(&ch).expect("vừa thêm");
            let manual = h.control & 0x7F;
            // Bus đang bận (đọc không được) không tính là bị ghi đè.
            let mut other = |r: u8, v: u8| self.chip.get(r).is_some_and(|x| x != v);
            if h.wrote != 0 && !slept && (other(CONTROL[ch], manual) || other(DUTY[ch], h.wrote)) {
                h.fights += 1;
            } else {
                h.fights = h.fights.saturating_sub(1);
            }
            h.still = if self.rpm[ch] < 200 { h.still + 1 } else { 0 };
            if h.fights >= 4 {
                fail = Some(fan_state::BUSY);
                break;
            }
            if h.still >= 5 {
                fail = Some(fan_state::STALLED);
                break;
            }
            if self.chip.put(CONTROL[ch], manual) && self.chip.put(DUTY[ch], duty) {
                h.wrote = duty;
            }
        }
        if let Some(s) = fail {
            self.release();
            self.refused = Some((o.fans, o.curve));
            self.state = s;
        } else {
            self.state = if self.held.is_empty() { fan_state::AUTO } else { fan_state::MANUAL };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<(Level, u32, bool)>>);
    impl Card for Fake {
        fn power(&self) -> (u32, u32, u32) { (250, 310, 300) }
        fn apply(&mut self, l: Level) -> Result<(), String> {
            if self.0.borrow().2 && l.risky() { return Err("hỏng".into()) }
            self.0.borrow_mut().0 = l;
            Ok(())
        }
        fn read(&self) -> Option<Level> { Some(self.0.borrow().0) }
        fn temp(&self) -> Option<u32> { Some(self.0.borrow().1) }
    }
    fn tmp(n: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("leopard-{n}-{}", std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }
    const STOCK_L: Level = Level { power: 300, core: 0, mem: 0, fan: 0 };
    const FAST: Level = Level { power: 310, core: 100, mem: 500, fan: 0 };
    fn ask(id: u32, keep: bool, gpu: Level) -> Order {
        Order { gpu_on: 1, gpu_id: id, gpu_keep: if keep { id } else { 0 }, gpu, ..Default::default() }.sealed()
    }
    struct Clock(Instant);
    impl Clock { fn run<C: Card>(&mut self, t: &mut Tuner<C>, o: Option<&Order>, n: u32) { for _ in 0..n { self.0 += Duration::from_secs(1); t.step(o, self.0) } } }

    #[test]
    fn unconfirmed_overclock_reverts() {
        let (f, mark, mut c) = (Fake::default(), tmp("oc1"), Clock(Instant::now()));
        let mut t = Tuner::new(f.clone(), mark.clone(), c.0);
        c.run(&mut t, Some(&ask(9, false, FAST)), 1);
        assert_eq!((t.state, f.0.borrow().0, mark.exists()), (gpu_state::TRIAL, FAST, true));
        c.run(&mut t, Some(&ask(9, false, FAST)), 25);
        assert_eq!((t.state, f.0.borrow().0, mark.exists()), (REVERTED, STOCK_L, false));
        // Bấm giữ muộn không làm nó sống lại.
        c.run(&mut t, Some(&ask(9, true, FAST)), 3);
        assert_eq!(f.0.borrow().0, STOCK_L);
        // Lần thử mới được giữ; lần thử sau thất bại thì về mức này, không về gốc.
        c.run(&mut t, Some(&ask(10, false, FAST)), 5);
        c.run(&mut t, Some(&ask(10, true, FAST)), 30);
        assert_eq!((t.state, f.0.borrow().0), (APPLIED, FAST));
        let more = Level { core: 200, ..FAST };
        c.run(&mut t, Some(&ask(11, false, more)), 25);
        assert_eq!((t.state, f.0.borrow().0), (REVERTED, FAST));
        // App biến mất.
        c.run(&mut t, None, 1);
        assert_eq!((f.0.borrow().0, mark.exists()), (STOCK_L, false));
    }

    #[test]
    fn crash_is_not_repeated() {
        let (f, mark, mut c) = (Fake::default(), tmp("oc2"), Clock(Instant::now()));
        let mut t = Tuner::new(f.clone(), mark.clone(), c.0);
        c.run(&mut t, Some(&ask(5, true, FAST)), 2);
        drop(t); // mất điện: không ai gọi reset
        assert!(mark.exists());
        let mut t = Tuner::new(f.clone(), mark.clone(), c.0);
        assert_eq!(f.0.borrow().0, STOCK_L);
        c.run(&mut t, Some(&ask(RESTORED, true, FAST)), 5);
        assert_eq!((t.state, f.0.borrow().0, mark.exists()), (CRASHED, STOCK_L, true));
        // Người dùng tự chọn lại thì vẫn được, qua bước thử.
        c.run(&mut t, Some(&ask(77, false, FAST)), 1);
        assert_eq!(t.state, gpu_state::TRIAL);
        t.reset();
        // Mức không tăng xung mà chết ngang: trả về, nhưng không coi là máy treo.
        let calm = Level { power: 250, ..Default::default() };
        c.run(&mut t, Some(&ask(RESTORED, true, calm)), 1);
        drop(t);
        let mut t = Tuner::new(f.clone(), mark.clone(), c.0);
        assert_eq!((f.0.borrow().0, mark.exists()), (STOCK_L, false));
        c.run(&mut t, Some(&ask(RESTORED, true, FAST)), 1);
        assert_eq!(t.state, APPLIED);
        t.close();
        assert!(!mark.exists());
    }

    #[test]
    fn limits_faults_and_heat() {
        let (f, mark, mut c) = (Fake::default(), tmp("oc3"), Clock(Instant::now()));
        let mut t = Tuner::new(f.clone(), mark.clone(), c.0);
        c.run(&mut t, Some(&ask(2, true, Level { power: 9999, core: 5000, mem: 90000, fan: 5 })), 1);
        assert_eq!(f.0.borrow().0, Level { power: 310, core: 300, mem: 2000, fan: 30 });
        // Card nóng thì quạt cố định bị bỏ, nguội mới dùng lại.
        f.0.borrow_mut().1 = 85;
        c.run(&mut t, Some(&ask(2, true, Level { power: 9999, core: 5000, mem: 90000, fan: 5 })), 1);
        assert_eq!(f.0.borrow().0.fan, 0);
        f.0.borrow_mut().1 = 60;
        c.run(&mut t, Some(&ask(2, true, Level { power: 9999, core: 5000, mem: 90000, fan: 5 })), 1);
        assert_eq!(f.0.borrow().0.fan, 30);
        // Driver khởi động lại xoá mức: không áp lại.
        f.0.borrow_mut().0 = STOCK_L;
        c.run(&mut t, Some(&ask(2, true, FAST)), 1);
        f.0.borrow_mut().0 = STOCK_L;
        c.run(&mut t, Some(&ask(2, true, FAST)), 6);
        assert_eq!((t.state, f.0.borrow().0), (LOST, STOCK_L));
        // Ngủ dậy thì áp lại.
        c.run(&mut t, Some(&ask(3, true, FAST)), 1);
        f.0.borrow_mut().0 = STOCK_L;
        c.0 += Duration::from_secs(3600);
        c.run(&mut t, Some(&ask(3, true, FAST)), 1);
        assert_eq!((t.state, f.0.borrow().0), (APPLIED, FAST));
        // Lệnh hỏng thì về mặc định.
        f.0.borrow_mut().2 = true;
        c.run(&mut t, Some(&ask(4, false, Level { core: 50, ..FAST })), 1);
        assert_eq!((t.state, f.0.borrow().0), (ERROR, STOCK_L));
    }

    #[derive(Clone)]
    struct Regs(Rc<RefCell<[u8; 256]>>);
    impl Regs {
        fn real() -> Self {
            let mut r = [0u8; 256];
            for ch in 0..6 {
                r[CONTROL[ch] as usize] = if matches!(ch, 0 | 4 | 5) { 0xD0 } else { 0xC0 };
                r[DUTY[ch] as usize] = if matches!(ch, 0 | 4) { 0x3F } else { 0x3D };
                r[TACH[ch].0 as usize] = 0xB6;
                r[TACH[ch].1 as usize] = 2;
            }
            Self(Rc::new(RefCell::new(r)))
        }
    }
    impl Chip for Regs {
        fn get(&mut self, r: u8) -> Option<u8> { Some(self.0.borrow()[r as usize]) }
        fn put(&mut self, r: u8, v: u8) -> bool {
            assert!(CASE_FANS.iter().any(|c| CONTROL[*c] == r || DUTY[*c] == r), "ghi ngoài kênh vỏ: {r:02X}");
            self.0.borrow_mut()[r as usize] = v;
            true
        }
    }
    fn blow(fans: u32) -> Order {
        Order { fans, curve: [45, 60, 80, 100], ..Default::default() }.sealed()
    }

    #[test]
    fn fans_restore_exact_original() {
        let (r, file, mut n) = (Regs::real(), tmp("fan1"), Instant::now());
        let before = *r.0.borrow();
        let mut f = Fans::new(r.clone(), file.clone(), n);
        // Xin mọi kênh: hai kênh CPU phải bị lờ đi (Regs sẽ báo nếu bị ghi).
        for _ in 0..12 { n += Duration::from_secs(1); f.step(Some(&blow(0xFF)), Some(60.0), n) }
        assert_eq!((f.state, f.percent, r.0.borrow()[0x16], r.0.borrow()[0x6B]), (fan_state::MANUAL, 60, 0x40, 153));
        assert_eq!((r.0.borrow()[0x15], r.0.borrow()[0xA7], f.rpm[1]), (0xD0, 0xD0, 675_000 / 0x2B6));
        assert!(file.exists());
        // Dịch vụ chết ngang rồi chạy lại.
        drop(f);
        let mut f = Fans::new(r.clone(), file.clone(), n);
        assert_eq!((*r.0.borrow(), file.exists()), (before, false));
        // Mất nhiệt độ, rồi app biến mất.
        f.step(Some(&blow(2)), Some(60.0), n);
        f.step(Some(&blow(2)), None, n);
        assert_eq!((f.state, *r.0.borrow()), (fan_state::NO_TEMP, before));
        f.step(Some(&blow(2)), Some(60.0), n);
        f.step(None, Some(60.0), n);
        assert_eq!((f.state, *r.0.borrow()), (fan_state::AUTO, before));
    }

    #[test]
    fn fans_give_up_safely() {
        let (r, file, mut n) = (Regs::real(), tmp("fan2"), Instant::now());
        let before = *r.0.borrow();
        let mut f = Fans::new(r.clone(), file, n);
        for _ in 0..10 {
            n += Duration::from_secs(1);
            f.step(Some(&blow(2)), Some(50.0), n);
            if f.state == fan_state::MANUAL { r.0.borrow_mut()[0x6B] = 0x11 }
        }
        assert_eq!((f.state, *r.0.borrow()), (fan_state::BUSY, before));
        // Quạt đang quay bỗng đứng.
        f.step(None, Some(50.0), n);
        f.step(Some(&blow(2)), Some(50.0), n);
        r.0.borrow_mut()[0x0E] = 0xFF;
        r.0.borrow_mut()[0x19] = 0xFF;
        for _ in 0..8 { n += Duration::from_secs(1); f.step(Some(&blow(2)), Some(50.0), n) }
        assert_eq!((f.state, r.0.borrow()[0x16], r.0.borrow()[0x6B]), (fan_state::STALLED, 0xC0, 0x3D));
    }

    #[test]
    fn curve_and_order() {
        let c = [45, 60, 80, 100];
        assert_eq!([20.0, 40.0, 50.0, 60.0, 75.0, 95.0].map(|t| curve(&c, t)), [45, 45, 53, 60, 80, 100]);
        assert_eq!((curve(&[0; 4], 50.0), curve(&[0; 4], 91.0)), (FLOOR, 100));
        let mut o = blow(2);
        assert!(o.valid());
        o.fans = 4;
        assert!(!o.valid());
    }
}
