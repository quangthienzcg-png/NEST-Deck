//! Ba luồng nền: đọc cảm biến, vẽ khung hình, nói chuyện với màn hình.

use crate::{director::{is_night, Director, Sample, Scene}, model::{GpuTune, Settings, Store, Theme}, protocol::{self as p, DeviceInfo}, render::{self, Renderer, View}, rig::{Rig, RigStatus}, sensors::{Reader, Stats}, tune::{fan_state, gpu_state, Level, Order, CASE_FANS, RESTORED}};
use serde::Serialize;
use std::{collections::BTreeMap, io::{self, Read, Write}, sync::{atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, Arc, Condvar, Mutex, MutexGuard}, thread, time::{Duration, Instant}};
use time::OffsetDateTime;
use tiny_skia::Pixmap;

#[derive(Serialize, Clone, Default, PartialEq, Debug)]
pub struct Status {
    /// searching | busy | connected | error
    pub state: String,
    pub port: String,
    pub model: String,
    pub version: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub error: String,
}

/// Thứ đang thật sự hiện trên màn hình và vì sao.
#[derive(Serialize, Clone, Default)]
pub struct Showing {
    pub theme_id: String,
    /// normal | heavy | away
    pub scene: String,
    pub night: bool,
    pub alert: Option<String>,
}

/// Tình trạng phần hiệu năng cho giao diện.
#[derive(Serialize, Clone, Default)]
pub struct TuneStatus {
    /// Dịch vụ phần cứng đang chạy và trả lời.
    pub online: bool,
    pub saved: GpuTune,
    /// Mức đang chạy thử, chờ bấm giữ.
    pub trying: Option<GpuTune>,
    pub trial: u32,
    pub gpu: &'static str,
    pub level: Level,
    pub power_range: [u32; 3],
    /// reverted | crashed | lost | error: vì sao mức vừa chọn không còn.
    pub notice: &'static str,
    pub fan: &'static str,
    pub percent: u32,
    pub rpm: [u32; 6],
}
#[derive(Default)]
struct Tuning {
    trying: Option<(u32, GpuTune)>,
    notice: &'static str,
}

#[derive(Default)]
struct Frame {
    seq: u64,
    jpeg: Arc<Vec<u8>>,
}

pub struct Engine {
    pub store: Store,
    settings: Mutex<Settings>,
    theme: Mutex<Theme>,
    /// Tăng mỗi khi theme hoặc cài đặt đổi, để biết lúc nào phải vẽ lại.
    generation: AtomicU64,
    tick: AtomicU64,
    /// Theme của cảnh tự động; `None` là dùng theme người dùng chọn.
    scene: Mutex<(Scene, Option<Theme>, Option<String>)>,
    showing: Mutex<Showing>,
    /// Đang chỉnh trong cửa sổ app thì không tự đổi theme.
    editing: AtomicBool,
    stats: Mutex<Stats>,
    status: Mutex<Status>,
    target: Mutex<(u32, u32, usize)>,
    frame: Mutex<Frame>,
    ready: Condvar,
    preview: Mutex<(u64, Arc<Vec<u8>>)>,
    stop: AtomicBool,
    rig: Mutex<RigStatus>,
    tuning: Mutex<Tuning>,
    tune: Mutex<TuneStatus>,
    /// Các luồng phải kết thúc gọn trước khi thoát.
    device: Mutex<Vec<thread::JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn new(store: Store) -> Arc<Self> {
        let settings = store.settings();
        let theme = store.theme(&settings.theme_id).or_else(|| store.themes().into_iter().next()).unwrap_or_default();
        Arc::new(Self {
            store,
            settings: Mutex::new(settings),
            theme: Mutex::new(theme),
            generation: AtomicU64::new(1),
            tick: AtomicU64::new(0),
            scene: Default::default(),
            showing: Default::default(),
            editing: AtomicBool::new(false),
            stats: Default::default(),
            status: Mutex::new(Status { state: "searching".into(), ..Default::default() }),
            target: Mutex::new((320, 240, 80 * 1024)),
            frame: Default::default(),
            ready: Condvar::new(),
            preview: Default::default(),
            stop: AtomicBool::new(false),
            rig: Default::default(), tuning: Default::default(), tune: Default::default(),
            device: Default::default(),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let e = self.clone();
        thread::spawn(move || e.sensor_loop());
        let e = self.clone();
        thread::spawn(move || e.render_loop());
        let e = self.clone();
        let r = self.clone();
        let t = self.clone();
        *lock(&self.device) = vec![thread::spawn(move || e.device_loop()), thread::spawn(move || r.rig_loop()), thread::spawn(move || t.tune_loop())];
    }

    /// Trả màn hình về trạng thái nghỉ trước khi thoát.
    pub fn shutdown(&self) {
        self.stop.store(true, Relaxed);
        self.ready.notify_all();
        for h in std::mem::take(&mut *lock(&self.device)) {
            let _ = h.join();
        }
    }

    pub fn settings(&self) -> Settings { lock(&self.settings).clone() }
    pub fn stats(&self) -> Stats { lock(&self.stats).clone() }
    pub fn status(&self) -> Status { lock(&self.status).clone() }
    pub fn theme(&self) -> Theme { lock(&self.theme).clone() }
    pub fn preview(&self) -> (u64, Arc<Vec<u8>>) { lock(&self.preview).clone() }

    pub fn showing(&self) -> Showing { lock(&self.showing).clone() }
    pub fn tune(&self) -> TuneStatus { lock(&self.tune).clone() }
    /// Chọn mức cho card. Mức có tăng xung phải chạy thử và được bấm giữ.
    pub fn try_gpu(&self, g: GpuTune) -> io::Result<()> {
        let mut t = lock(&self.tuning);
        t.notice = "";
        if g.profile != "stock" && g.level.risky() {
            let id = OffsetDateTime::now_utc().unix_timestamp_nanos() as u32 | 2;
            t.trying = Some((id, g));
            self.generation.fetch_add(1, Relaxed);
            return Ok(());
        }
        t.trying = None;
        self.update_settings(|s| s.gpu = g)
    }
    /// Giữ hoặc bỏ mức đang thử.
    pub fn settle_gpu(&self, keep: bool) -> io::Result<()> {
        match lock(&self.tuning).trying.take() {
            Some((_, g)) if keep => self.update_settings(|s| s.gpu = g),
            _ => {
                self.generation.fetch_add(1, Relaxed);
                Ok(())
            }
        }
    }
    /// Sửa và lưu trong một lần khoá, để hai nơi cùng sửa không xoá phần của nhau.
    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let mut s = lock(&self.settings);
        let mut next = s.clone();
        f(&mut next);
        self.store.save_settings(&next)?;
        *s = next;
        self.generation.fetch_add(1, Relaxed);
        Ok(())
    }
    pub fn rig(&self) -> RigStatus { lock(&self.rig).clone() }
    pub fn set_editing(&self, on: bool) { self.editing.store(on, Relaxed) }

    pub fn set_settings(&self, s: Settings) {
        *lock(&self.settings) = s;
        self.generation.fetch_add(1, Relaxed);
    }
    pub fn set_theme(&self, t: Theme) {
        *lock(&self.theme) = t;
        self.generation.fetch_add(1, Relaxed);
    }

    fn running(&self) -> bool { !self.stop.load(Relaxed) }
    fn nap(&self, d: Duration) {
        let end = Instant::now() + d;
        while self.running() && Instant::now() < end {
            thread::sleep(Duration::from_millis(50).min(d));
        }
    }

    fn sensor_loop(&self) {
        let mut r = Reader::new();
        let mut director = Director::default();
        while self.running() {
            let (now, bridge) = r.read();
            lock(&self.stats).push(now, bridge);
            let auto = self.settings().auto;
            let (scene, alert) = director.step(Sample::take(&self.stats()), &auto);
            let id = match scene { Scene::Normal => "", Scene::Heavy => &auto.heavy_theme, Scene::Away => &auto.away_theme };
            let theme = if id.is_empty() { None } else { self.store.theme(id) };
            *lock(&self.scene) = (scene, theme, alert);
            self.tick.fetch_add(1, Relaxed);
            self.nap(Duration::from_secs(1));
        }
    }

    /// Gửi mong muốn cho dịch vụ mỗi giây; dừng gửi là mọi thứ về mặc định.
    fn tune_loop(&self) {
        let (mut client, mut orders) = (crate::cpu::Client::new(), crate::cpu::Orders::new());
        while self.running() {
            let gen = self.generation.load(Relaxed);
            let c = client.read();
            let mut s = self.settings();
            let mut t = lock(&self.tuning);
            let bad = c.map_or("", |c| match c.gpu_state {
                gpu_state::REVERTED => "reverted",
                gpu_state::CRASHED => "crashed",
                gpu_state::LOST => "lost",
                gpu_state::ERROR => "error",
                _ => "",
            });
            let id = c.map_or(0, |c| c.gpu_id);
            if bad != "" && t.trying.as_ref().is_some_and(|x| x.0 == id) {
                t.trying = None;
                t.notice = bad;
            } else if bad != "" && id == RESTORED && s.gpu.profile != "stock" {
                // Mức đã lưu gây chuyện: bỏ hẳn, không thử lại ở lần mở sau.
                t.notice = bad;
                let _ = self.update_settings(|s| s.gpu = GpuTune::default());
                s = self.settings();
            }
            if c.is_none() && t.trying.take().is_some() {
                t.notice = "error";
            }
            let trying = t.trying.clone();
            let notice = t.notice;
            drop(t);

            let mut o = Order { fans: if s.fans.enabled { CASE_FANS.iter().fold(0, |a, c| a | 1 << c) } else { 0 }, curve: s.fans.points(), ..Default::default() };
            match &trying {
                Some((id, g)) => (o.gpu_on, o.gpu_id, o.gpu) = (1, *id, g.level),
                None if s.gpu.profile != "stock" => (o.gpu_on, o.gpu_id, o.gpu_keep, o.gpu) = (1, RESTORED, RESTORED, s.gpu.level),
                None => {}
            }
            orders.send(o, c.is_some());

            let c = c.unwrap_or_default();
            *lock(&self.tune) = TuneStatus {
                online: c.seq() != 0,
                saved: s.gpu,
                trial: if trying.as_ref().is_some_and(|x| x.0 == c.gpu_id) { c.trial } else { 0 },
                trying: trying.map(|x| x.1),
                gpu: match c.gpu_state { gpu_state::NONE => "none", gpu_state::APPLIED => "applied", gpu_state::TRIAL => "trial", _ => "stock" },
                level: c.gpu,
                power_range: c.power_range,
                notice,
                fan: match c.fan_state { fan_state::NONE => "none", fan_state::MANUAL => "manual", fan_state::BUSY => "busy", fan_state::STALLED => "stalled", fan_state::NO_TEMP => "notemp", _ => "auto" },
                percent: c.fan_percent,
                rpm: c.rpm,
            };
            let end = Instant::now() + Duration::from_secs(1);
            while self.running() && Instant::now() < end && gen == self.generation.load(Relaxed) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        orders.send(Order::default(), true);
    }

    fn rig_loop(&self) {
        let mut rig = Rig::new();
        while self.running() {
            let (s, stats) = (self.settings(), self.stats());
            let (scene, _, alert) = lock(&self.scene).clone();
            let hour = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc()).hour();
            let night = s.auto.night && is_night(hour, s.auto.night_from, s.auto.night_to);
            let mut lights = s.lights.clone();
            let mut why = "";
            for (on, rule, name) in [(night, &s.auto.night_lights, "night"), (scene == Scene::Away, &s.auto.away_lights, "away")] {
                if on && rule != "keep" {
                    lights = lights.under(rule);
                    why = name;
                }
            }
            rig.status.rule = why.into();
            rig.step(&s.case_screen, &lights, &stats, s.fahrenheit, alert.as_deref());
            *lock(&self.rig) = rig.status.clone();
            // Đổi cài đặt thì phản hồi ngay, không đợi hết giây.
            let gen = self.generation.load(Relaxed);
            let end = Instant::now() + Duration::from_secs(1);
            while self.running() && Instant::now() < end && gen == self.generation.load(Relaxed) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        rig.case_off();
    }

    fn render_loop(&self) {
        const FADE: f32 = 0.45;
        let mut r = Renderer::new(self.store.clone());
        let start = Instant::now();
        let mut last_key = None;
        let mut last_px: Option<(String, Pixmap)> = None;
        let mut fade: Option<(Pixmap, Instant)> = None;
        let mut smooth: BTreeMap<String, f32> = BTreeMap::new();
        while self.running() {
            let began = Instant::now();
            let secs = start.elapsed().as_secs_f64();
            let gen = self.generation.load(Relaxed);
            let (set, target) = (self.settings(), *lock(&self.target));
            let (scene, scene_theme, alert) = lock(&self.scene).clone();
            let auto = scene_theme.filter(|_| !self.editing.load(Relaxed));
            let scene = if auto.is_some() { scene } else { Scene::Normal };
            let theme = auto.unwrap_or_else(|| self.theme());
            let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
            let night = set.auto.night && is_night(now.hour(), set.auto.night_from, set.auto.night_to);
            *lock(&self.showing) = Showing { theme_id: theme.id.clone(), scene: scene.name().into(), night, alert: alert.clone() };

            let stats = self.stats();
            let moving = ease(&mut smooth, &stats.now);
            let video = r.video(&theme.background, secs);
            let switched = last_px.as_ref().is_some_and(|(id, _)| *id != theme.id);
            if switched {
                fade = last_px.take().map(|(_, p)| (p, Instant::now()));
            }
            fade = fade.filter(|(_, t)| t.elapsed().as_secs_f32() < FADE);
            // Có video thì chỉ vẽ theo nhịp video; số liệu mới đi cùng khung kế tiếp.
            let slow = if video.is_some() { (0, 0) } else { (self.tick.load(Relaxed), now.second()) };
            let key = (gen, slow, video.map(|v| v.0), target, night, theme.id.clone());
            let animating = fade.is_some() || (moving && video.is_none());
            if animating || last_key.as_ref() != Some(&key) {
                last_key = Some(key);
                let (w, h, max) = target;
                let (lw, lh) = if set.rotate % 180 == 90 { (h, w) } else { (w, h) };
                let view = View { stats: &stats, smooth: &smooth, fahrenheit: set.fahrenheit, now, secs, alert: alert.as_deref() };
                if let Some(mut px) = r.draw(&theme, &view, lw, lh) {
                    last_px = Some((theme.id.clone(), px.clone()));
                    if let Some((old, t)) = &fade {
                        render::crossfade(&mut px, old, t.elapsed().as_secs_f32() / FADE);
                    }
                    let level = if night { set.brightness.min(set.auto.night_brightness) } else { set.brightness };
                    // `finish` xoay cả khung nên kích thước ra luôn khớp thiết bị.
                    let (rgb, ow, oh) = render::finish(&px, level, set.rotate);
                    let jpeg = Arc::new(render::jpeg(&rgb, ow, oh, max));
                    let shown = if level == 100 && set.rotate == 0 { jpeg.clone() } else {
                        let (rgb, w, h) = render::finish(&px, 100, 0);
                        Arc::new(render::jpeg(&rgb, w, h, usize::MAX))
                    };
                    let mut f = lock(&self.frame);
                    f.seq += 1;
                    f.jpeg = jpeg;
                    *lock(&self.preview) = (f.seq, shown);
                    drop(f);
                    self.ready.notify_all();
                }
            }
            // Dò gấp đôi tốc độ video để không lỡ khung; khung trùng thì không vẽ lại.
            let rate = video.map_or(if animating { 25.0 } else { 20.0 }, |v| v.1.min(30.0) * 2.0);
            thread::sleep(Duration::from_secs_f32(1.0 / rate).saturating_sub(began.elapsed()));
        }
    }

    fn set_status(&self, s: Status) { *lock(&self.status) = s; }

    fn device_loop(&self) {
        while self.running() {
            let port = serialport::available_ports().unwrap_or_default().into_iter().find(|x| {
                matches!(&x.port_type, serialport::SerialPortType::UsbPort(u) if u.vid == p::VID && p::PIDS.contains(&u.pid))
            });
            let Some(port) = port else {
                self.set_status(Status { state: "searching".into(), ..Default::default() });
                self.nap(Duration::from_secs(1));
                continue;
            };
            let name = port.port_name;
            match serialport::new(&name, p::BAUD).timeout(Duration::from_millis(2000)).dtr_on_open(true).open() {
                Err(e) => self.set_status(Status { state: "busy".into(), port: name, error: e.to_string(), ..Default::default() }),
                Ok(mut s) => {
                    let _ = s.write_request_to_send(true);
                    if let Err(e) = self.session(&mut Serial(s), &name) {
                        self.set_status(Status { state: "error".into(), port: name, error: e.to_string(), ..Default::default() });
                    }
                }
            }
            self.nap(Duration::from_secs(2));
        }
    }

    fn session(&self, l: &mut dyn Link, port: &str) -> io::Result<()> {
        let info = handshake(l)?;
        if info.is_raw_rgb() {
            return Err(io::Error::other(format!("Mẫu màn hình {} chưa được hỗ trợ", info.model)));
        }
        let ver = info.version_num();
        *lock(&self.target) = (info.width, info.height, info.max_jpeg());
        let mut status = Status { state: "connected".into(), port: port.into(), model: info.model.clone(), version: info.version.clone(), width: info.width, height: info.height, ..Default::default() };
        self.set_status(status.clone());
        let r = self.stream(l, ver, &mut status);
        if r.is_ok() {
            l.send(&p::FLUSH)?;
            if ver >= 3.1 {
                l.send(&p::command(p::CMD_CLOSE, &[]))?;
                l.receive(Duration::from_millis(300))?;
            }
        }
        r
    }

    fn stream(&self, l: &mut dyn Link, ver: f32, status: &mut Status) -> io::Result<()> {
        l.send(&p::command(p::CMD_LIVE, &[]))?;
        let (mut alive, mut window, mut count, mut seq) = (Instant::now(), Instant::now(), 0u32, 0);
        while self.running() {
            let jpeg = {
                let f = lock(&self.frame);
                // Ảnh tĩnh vẫn gửi lại 10 lần/giây để màn hình không rời chế độ trực tiếp.
                let (f, _) = self.ready.wait_timeout_while(f, Duration::from_millis(100), |f| f.seq == seq && self.running()).unwrap_or_else(|e| e.into_inner());
                seq = f.seq;
                f.jpeg.clone()
            };
            if !jpeg.is_empty() && self.running() {
                l.send(&p::frame(&jpeg, ver))?;
                count += 1;
            }
            if alive.elapsed() >= Duration::from_millis(1500) {
                l.send(&p::command(p::CMD_LIVE, &[]))?;
                l.receive(Duration::ZERO)?;
                alive = Instant::now();
            }
            if window.elapsed() >= Duration::from_secs(1) {
                status.fps = (count as f32 / window.elapsed().as_secs_f32()).round() as u32;
                self.set_status(status.clone());
                (window, count) = (Instant::now(), 0);
            }
        }
        Ok(())
    }
}

/// Đưa giá trị hiển thị tiến dần tới số đo mới; trả về true khi còn đang chạy.
fn ease(shown: &mut BTreeMap<String, f32>, now: &BTreeMap<String, f32>) -> bool {
    let mut moving = false;
    for (k, &to) in now {
        let v = shown.entry(k.clone()).or_insert(to);
        if (to - *v).abs() > 0.004 * to.abs().max(25.0) {
            *v += (to - *v) * 0.22;
            moving = true;
        } else {
            *v = to;
        }
    }
    moving
}

/// Đường truyền tối thiểu, tách riêng để kiểm thử không cần phần cứng.
pub trait Link {
    fn send(&mut self, b: &[u8]) -> io::Result<()>;
    /// Gom dữ liệu đến trong khoảng thời gian cho trước.
    fn receive(&mut self, wait: Duration) -> io::Result<Vec<u8>>;
}

struct Serial(Box<dyn serialport::SerialPort>);
impl Link for Serial {
    fn send(&mut self, b: &[u8]) -> io::Result<()> { self.0.write_all(b) }
    fn receive(&mut self, wait: Duration) -> io::Result<Vec<u8>> {
        let (end, mut out) = (Instant::now() + wait, vec![]);
        loop {
            let n = self.0.bytes_to_read()? as usize;
            if n > 0 {
                let at = out.len();
                out.resize(at + n, 0);
                let got = self.0.read(&mut out[at..])?;
                out.truncate(at + got);
            }
            if Instant::now() >= end {
                return Ok(out);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub fn handshake(l: &mut dyn Link) -> io::Result<DeviceInfo> {
    l.send(&p::FLUSH)?;
    l.send(&[0; 4])?;
    l.receive(Duration::from_millis(200))?;
    l.send(&p::command(p::CMD_INFO, &[]))?;
    let (end, mut buf) = (Instant::now() + Duration::from_secs(3), vec![]);
    while Instant::now() < end {
        buf.extend(l.receive(Duration::from_millis(50))?);
        if let Some(info) = p::parse_info(&buf) {
            if info.version_num() >= 2.8 {
                l.send(&p::command(p::CMD_IDLE_TIMEOUT, &[0, 3]))?;
                l.receive(Duration::from_millis(200))?;
            }
            return Ok(info);
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "Màn hình không trả lời"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Màn hình giả: hiểu đúng giao thức và từ chối khung sai tổng.
    struct Fake { reply: Vec<u8>, cmds: Vec<u8>, frames: usize, engine: Option<Arc<Engine>> }
    impl Link for Fake {
        fn send(&mut self, b: &[u8]) -> io::Result<()> {
            if b == p::FLUSH || b == [0; 4] { return Ok(()) }
            let (body, sum) = b.split_at(b.len() - 2);
            let want = body.iter().fold(0u16, |a, &x| a.wrapping_add(x as u16));
            assert_eq!(want.to_le_bytes(), sum);
            if b.starts_with(&[0x55, 0xAA]) {
                self.cmds.push(b[4]);
                if b[4] == p::CMD_INFO {
                    self.reply = p::command(6, br#"{"data":{"width":320,"height":240,"model":"TXW818-ST7789S-2.8inch-ver","version":"3.1"}}"#);
                }
            } else {
                assert_eq!(u32::from_le_bytes(b[..4].try_into().unwrap()) as usize, b.len() - 6);
                let i = image::load_from_memory(&body[4..]).unwrap();
                assert_eq!((i.width(), i.height()), (320, 240));
                self.frames += 1;
                if self.frames == 25 { self.engine.as_ref().unwrap().stop.store(true, Relaxed) }
            }
            Ok(())
        }
        fn receive(&mut self, _: Duration) -> io::Result<Vec<u8>> {
            let n = self.reply.len().min(40); // trả lời bị cắt khúc như thật
            Ok(self.reply.drain(..n).collect())
        }
    }

    #[test]
    fn full_session_against_fake_screen() {
        let dir = std::env::temp_dir().join(format!("leopard-test-{}", std::process::id()));
        let e = Engine::new(Store::open(dir.clone()).unwrap());
        let r = e.clone();
        let t = thread::spawn(move || r.render_loop());
        let mut f = Fake { reply: vec![], cmds: vec![], frames: 0, engine: Some(e.clone()) };
        e.session(&mut f, "TEST").unwrap();
        t.join().unwrap();
        assert_eq!(f.frames, 25);
        assert_eq!(f.cmds[..3], [p::CMD_INFO, p::CMD_IDLE_TIMEOUT, p::CMD_LIVE]);
        assert_eq!(f.cmds.last(), Some(&p::CMD_CLOSE));
        assert_eq!(e.status().model, "TXW818-ST7789S-2.8inch-ver");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
