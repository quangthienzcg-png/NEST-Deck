use crate::{media::Player, model::{Background, Store, Theme, Widget}, sensors::Stats};
use ab_glyph::{Font, FontVec, Glyph, PxScale, ScaleFont};
use std::collections::{BTreeMap, HashMap};
use time::OffsetDateTime;
use tiny_skia::{Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke, Transform};

pub const W: f32 = 320.0;
pub const H: f32 = 240.0;

/// Mọi thứ thay đổi theo thời gian mà một khung hình cần biết.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub stats: &'a Stats,
    /// Giá trị đã làm mượt, dùng cho vòng đo và thanh.
    pub smooth: &'a BTreeMap<String, f32>,
    pub fahrenheit: bool,
    pub now: OffsetDateTime,
    pub secs: f64,
    pub alert: Option<&'a str>,
}

enum Bg {
    None,
    Image(Pixmap),
    Video(Player, usize, Pixmap),
}

pub struct Renderer {
    store: Store,
    fonts: HashMap<&'static str, FontVec>,
    bg_key: (String, String),
    bg: Bg,
}

const FONTS: [(&str, &str); 6] = [("bahnschrift", "bahnschrift.ttf"), ("segoe", "segoeui.ttf"), ("semibold", "seguisb.ttf"), ("mono", "consolab.ttf"), ("impact", "impact.ttf"), ("serif", "georgiab.ttf")];

impl Renderer {
    pub fn new(store: Store) -> Self {
        let dir = std::path::Path::new(&std::env::var("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
        let fonts = FONTS.iter().filter_map(|(k, f)| Some((*k, FontVec::try_from_vec(std::fs::read(dir.join(f)).ok()?).ok()?))).collect();
        Self { store, fonts, bg_key: Default::default(), bg: Bg::None }
    }

    fn load_bg(&mut self, b: &Background) {
        let key = (b.kind.clone(), b.media.clone());
        if key == self.bg_key {
            return;
        }
        self.bg_key = key;
        let path = self.store.media(&b.media);
        self.bg = match b.kind.as_str() {
            "image" => image::open(path).ok().and_then(|i| pixmap(&i.into_rgb8())).map_or(Bg::None, Bg::Image),
            "video" => Player::open(&path).and_then(|mut p| {
                let first = pixmap(&p.read(0)?)?;
                Some(Bg::Video(p, 0, first))
            }).unwrap_or(Bg::None),
            _ => Bg::None,
        };
    }

    /// (khung hình video cần hiện, tốc độ). `None` khi nền là tĩnh.
    pub fn video(&mut self, b: &Background, secs: f64) -> Option<(usize, f32)> {
        self.load_bg(b);
        match &self.bg {
            Bg::Video(p, ..) => Some((p.frame_at(secs), p.fps())),
            _ => None,
        }
    }

    /// Thời điểm có khung sáng nhất, để ảnh thu nhỏ không rơi vào đoạn đen.
    pub fn brightest(&mut self, b: &Background) -> f64 {
        self.load_bg(b);
        let Bg::Video(p, ..) = &mut self.bg else { return 0.0 };
        let (n, fps) = (p.len(), p.fps() as f64);
        let mut best = (0u64, 0);
        for i in (0..8).map(|i| i * n / 8) {
            let sum = p.read(i).map_or(0, |f| f.as_raw().iter().step_by(31).map(|v| *v as u64).sum());
            if sum > best.0 { best = (sum, i) }
        }
        (best.1 as f64 + 0.5) / fps
    }

    /// Vẽ theme lên khung `w`×`h`, giữ tỉ lệ 4:3 và canh giữa.
    pub fn draw(&mut self, t: &Theme, v: &View, w: u32, h: u32) -> Option<Pixmap> {
        self.load_bg(&t.background);
        let mut c = Pixmap::new(w, h)?;
        let s = (w as f32 / W).min(h as f32 / H);
        let (ox, oy) = ((w as f32 - W * s) / 2.0, (h as f32 - H * s) / 2.0);
        c.fill(color(&t.background.color));
        self.background(&mut c, &t.background, v.secs, w as f32, h as f32);
        let tf = Transform::from_row(s, 0.0, 0.0, s, ox, oy);
        let halo = !matches!(self.bg, Bg::None);
        for wd in &t.widgets {
            self.widget(&mut c, wd, v, halo, tf);
        }
        if let Some(who) = v.alert {
            self.alert(&mut c, who, v, tf);
        }
        Some(c)
    }

    fn background(&mut self, c: &mut Pixmap, b: &Background, secs: f64, w: f32, h: f32) {
        let Some(full) = Rect::from_xywh(0.0, 0.0, w, h) else { return };
        if b.kind == "gradient" {
            let stops = vec![GradientStop::new(0.0, color(&b.color)), GradientStop::new(1.0, color(&b.color2))];
            if let Some(shader) = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(w * 0.3, h), stops, SpreadMode::Pad, Transform::identity()) {
                c.fill_rect(full, &Paint { shader, ..Default::default() }, Transform::identity(), None);
            }
        }
        let img = match &mut self.bg {
            Bg::None => return,
            Bg::Image(p) => p,
            Bg::Video(p, shown, px) => {
                let i = p.frame_at(secs);
                if i != *shown {
                    if let Some(f) = p.read(i).and_then(|f| pixmap(&f)) {
                        *px = f;
                    }
                    *shown = i;
                }
                px
            }
        };
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let k = (w / iw).max(h / ih) * b.zoom.clamp(0.1, 8.0);
        // x, y trong [-1, 1]: dịch theo phần ảnh dư ra ngoài khung.
        let (x, y) = ((w - iw * k) / 2.0 * (1.0 + b.x), (h - ih * k) / 2.0 * (1.0 + b.y));
        let q = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
        c.draw_pixmap(0, 0, img.as_ref(), &q, Transform::from_row(k, 0.0, 0.0, k, x, y), None);
        if b.dim > 0.0 {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba(0.0, 0.0, 0.0, b.dim.min(1.0)).unwrap_or(Color::BLACK));
            c.fill_rect(full, &p, Transform::identity(), None);
        }
    }

    fn widget(&self, c: &mut Pixmap, w: &Widget, view: &View, halo: bool, tf: Transform) {
        // Chưa bật bộ đọc nhiệt độ thì hiện tải CPU (kèm dấu %) thay vì "--".
        let metric = if w.metric == "cpu.temp" && view.stats.get("cpu.temp").is_none() { "cpu.load" } else { w.metric.as_str() };
        let v = view.stats.get(metric);
        let frac = v.map_or(0.0, |v| fraction(metric, view.smooth.get(metric).copied().unwrap_or(v)));
        let hot = if w.heat && metric.ends_with(".temp") { heat(v.unwrap_or(0.0)) } else { 0.0 };
        let col = mix(color(&w.color), hot);
        match w.kind.as_str() {
            "text" => self.text(c, w, &w.text, "", col, halo, tf),
            "clock" => self.text(c, w, &clock(&w.text, view.now), "", col, halo, tf),
            "value" => {
                let (n, u) = format_value(metric, v, view.fahrenheit);
                self.text(c, w, &n, u, col, halo, tf);
            }
            "ring" => {
                let sw = w.size.clamp(1.0, 40.0);
                let r = (w.w.min(w.h) - sw) / 2.0;
                let (cx, cy) = (w.x + w.w / 2.0, w.y + w.h / 2.0);
                arc(c, cx, cy, r, 1.0, sw, color(&w.track), tf);
                if frac > 0.0 {
                    arc(c, cx, cy, r, frac, sw, col, tf);
                }
            }
            "bar" => {
                pill(c, w.x, w.y, w.w, w.h, color(&w.track), tf);
                if frac > 0.0 {
                    pill(c, w.x, w.y, (w.w * frac).max(w.h.min(w.w)), w.h, col, tf);
                }
            }
            "spark" => spark(c, w, metric, col, view.stats, tf),
            _ => {}
        }
    }

    /// Dải cảnh báo nhiệt, đè lên đáy mọi theme.
    fn alert(&self, c: &mut Pixmap, who: &str, v: &View, tf: Transform) {
        let Some(bar) = Rect::from_xywh(0.0, 196.0, W, 44.0) else { return };
        c.fill_rect(bar, &paint(Color::from_rgba8(196, 38, 24, 255)), tf, None);
        let key = if who == "GPU" { "gpu.temp" } else { "cpu.temp" };
        let (n, u) = format_value(key, v.stats.get(key), v.fahrenheit);
        let w = |x, w, size, align: &str| Widget { x, y: 196.0, w, h: 44.0, size, align: align.into(), font: "semibold".into(), ..Default::default() };
        self.text(c, &w(16.0, 190.0, 20.0, "left"), &format!("{who} đang nóng"), "", Color::WHITE, false, tf);
        self.text(c, &Widget { font: "bahnschrift".into(), ..w(210.0, 94.0, 30.0, "right") }, &n, u, Color::WHITE, false, tf);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&self, c: &mut Pixmap, w: &Widget, main: &str, unit: &str, col: Color, halo: bool, tf: Transform) {
        let Some(font) = self.fonts.get(w.font.as_str()).or_else(|| self.fonts.get("segoe")).or_else(|| self.fonts.values().next()) else { return };
        let em = font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
        let measure = |s: &str, px: f32| layout(font, s, px * em).1;
        let mut size = w.size.clamp(4.0, 240.0);
        let gap = if unit.is_empty() { 0.0 } else { 0.06 };
        let width = |z: f32| measure(main, z) + z * gap + measure(unit, z * 0.5);
        let full = width(size);
        if full > w.w && full > 0.0 {
            size *= w.w / full;
        }
        let full = width(size);
        let x = w.x + match w.align.as_str() { "center" => (w.w - full) / 2.0, "right" => w.w - full, _ => 0.0 };
        let cap = font.outline_glyph(font.glyph_id('H').with_scale(PxScale::from(size * em))).map_or(size * 0.7, |g| g.px_bounds().height());
        let base = w.y + (w.h + cap) / 2.0;
        let k = tf.sx;
        let mut put = |s: &str, x: f32, px: f32, dy: f32, col: Color| {
            for mut g in layout(font, s, px * em * k).0 {
                g.position.x += tf.tx + x * k;
                g.position.y = tf.ty + (base + dy) * k;
                if let Some(o) = font.outline_glyph(g) {
                    let b = o.px_bounds();
                    o.draw(|gx, gy, a| blend(c, b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, col, a));
                }
            }
        };
        let ux = x + measure(main, size) + size * gap;
        // Trên ảnh và video, viền tối mờ giữ chữ đọc được ở cả đoạn sáng.
        let shade = Color::from_rgba8(0, 0, 0, 90);
        let passes: &[(f32, f32)] = if halo { &[(0.0, 1.4), (-1.0, 0.3), (1.0, 0.3), (0.0, -0.8)] } else { &[] };
        for &(dx, dy) in passes {
            put(main, x + dx, size, dy, shade);
            put(unit, ux + dx, size * 0.5, dy, shade);
        }
        put(main, x, size, 0.0, col);
        put(unit, ux, size * 0.5, 0.0, col);
    }
}

fn layout(font: &FontVec, s: &str, px: f32) -> (Vec<Glyph>, f32) {
    let f = font.as_scaled(PxScale::from(px));
    let (mut x, mut prev, mut out) = (0.0, None, vec![]);
    for ch in s.chars() {
        let id = f.glyph_id(ch);
        if let Some(p) = prev {
            x += f.kern(p, id);
        }
        out.push(id.with_scale_and_position(PxScale::from(px), ab_glyph::point(x, 0.0)));
        x += f.h_advance(id);
        prev = Some(id);
    }
    (out, x)
}

fn blend(c: &mut Pixmap, x: i32, y: i32, col: Color, a: f32) {
    if x < 0 || y < 0 || x >= c.width() as i32 || y >= c.height() as i32 {
        return;
    }
    let a = a.min(1.0) * col.alpha();
    let i = (y as usize * c.width() as usize + x as usize) * 4;
    let d = &mut c.data_mut()[i..i + 4];
    for (d, s) in d.iter_mut().zip([col.red(), col.green(), col.blue(), 1.0]) {
        *d = (*d as f32 * (1.0 - a) + s * 255.0 * a + 0.5) as u8;
    }
}

/// 0 khi mát, 1 khi rất nóng.
fn heat(t: f32) -> f32 {
    ((t - 75.0) / 13.0).clamp(0.0, 1.0)
}
fn mix(c: Color, hot: f32) -> Color {
    let l = |a: f32, b: f32| a + (b - a) * hot;
    Color::from_rgba(l(c.red(), 1.0), l(c.green(), 0.27), l(c.blue(), 0.2), c.alpha()).unwrap_or(c)
}

/// Hoà `old` vào `new`; t từ 0 (toàn cũ) tới 1 (toàn mới).
pub fn crossfade(new: &mut Pixmap, old: &Pixmap, t: f32) {
    if new.width() != old.width() || new.height() != old.height() {
        return;
    }
    let a = ((1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)) * 256.0) as u32;
    for (n, o) in new.data_mut().iter_mut().zip(old.data()) {
        *n = ((*n as u32 * a + *o as u32 * (256 - a)) >> 8) as u8;
    }
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}
fn arc(c: &mut Pixmap, cx: f32, cy: f32, r: f32, frac: f32, sw: f32, col: Color, tf: Transform) {
    let n = (90.0 * frac).ceil().max(1.0) as i32;
    let mut pb = PathBuilder::new();
    for i in 0..=n {
        let a = (135.0 + 270.0 * frac * i as f32 / n as f32).to_radians();
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    if let Some(p) = pb.finish() {
        c.stroke_path(&p, &paint(col), &Stroke { width: sw, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, tf, None);
    }
}
fn pill(c: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, col: Color, tf: Transform) {
    let r = w.min(h) / 2.0;
    let mut pb = PathBuilder::new();
    if w >= h { pb.move_to(x + r, y + r); pb.line_to(x + w - r + 0.01, y + r) } else { pb.move_to(x + r, y + r); pb.line_to(x + r, y + h - r) }
    if let Some(p) = pb.finish() {
        c.stroke_path(&p, &paint(col), &Stroke { width: r * 2.0, line_cap: LineCap::Round, ..Default::default() }, tf, None);
    }
}
fn spark(c: &mut Pixmap, w: &Widget, metric: &str, col: Color, stats: &Stats, tf: Transform) {
    let mut faint = col;
    faint.apply_opacity(0.3);
    if let Some(r) = Rect::from_xywh(w.x, w.y + w.h - 1.0, w.w, 1.0) {
        c.fill_rect(r, &paint(faint), tf, None);
    }
    let Some(hist) = stats.history.get(metric).filter(|h| h.len() > 1) else { return };
    let peak = hist.iter().cloned().fold(0.0, f32::max).max(0.01);
    let scale = |v: f32| if metric.starts_with("net.") { v / peak } else { fraction(metric, v) };
    let n = 60usize;
    let vals: Vec<f32> = hist.iter().rev().take(n).rev().copied().collect();
    let step = w.w / (n - 1) as f32;
    let x0 = w.x + w.w - step * (vals.len() - 1) as f32;
    let y = |v: f32| w.y + w.h - 1.0 - scale(v) * (w.h - 3.0);
    let (mut line, mut area) = (PathBuilder::new(), PathBuilder::new());
    area.move_to(x0, w.y + w.h);
    for (i, v) in vals.iter().enumerate() {
        let x = x0 + step * i as f32;
        if i == 0 { line.move_to(x, y(*v)) } else { line.line_to(x, y(*v)) }
        area.line_to(x, y(*v));
    }
    area.line_to(w.x + w.w, w.y + w.h);
    area.close();
    let mut soft = col;
    soft.apply_opacity(0.22);
    if let Some(p) = area.finish() {
        c.fill_path(&p, &paint(soft), FillRule::Winding, tf, None);
    }
    if let Some(p) = line.finish() {
        c.stroke_path(&p, &paint(col), &Stroke { width: 1.8, line_join: LineJoin::Round, ..Default::default() }, tf, None);
    }
}

fn pixmap(i: &image::RgbImage) -> Option<Pixmap> {
    let mut p = Pixmap::new(i.width(), i.height())?;
    for (d, s) in p.data_mut().chunks_exact_mut(4).zip(i.as_raw().chunks_exact(3)) {
        d.copy_from_slice(&[s[0], s[1], s[2], 255]);
    }
    Some(p)
}

fn color(hex: &str) -> Color {
    let n = hex.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or(0xFFFFFF);
    Color::from_rgba8((n >> 16) as u8, (n >> 8) as u8, n as u8, 255)
}

pub fn fraction(metric: &str, v: f32) -> f32 {
    let max = match metric.split('.').next_back().unwrap_or("") {
        "clock" => 6000.0,
        "power" => 300.0,
        "fan" => 3000.0,
        "used" => 64.0,
        _ => 100.0,
    };
    (v / max).clamp(0.0, 1.0)
}

pub fn format_value(metric: &str, v: Option<f32>, fahrenheit: bool) -> (String, &'static str) {
    let kind = metric.split('.').next_back().unwrap_or("");
    let unit = match kind {
        "temp" if fahrenheit => "°F",
        "temp" => "°C",
        "clock" => "GHz",
        "power" => "W",
        "fan" => "rpm",
        "used" => "GB",
        "down" | "up" => "MB/s",
        _ => "%",
    };
    let Some(v) = v else { return ("--".into(), unit) };
    let s = match kind {
        "temp" if fahrenheit => format!("{:.0}", v * 1.8 + 32.0),
        "clock" => format!("{:.2}", v / 1000.0),
        "used" | "down" | "up" => format!("{v:.1}"),
        _ => format!("{v:.0}"),
    };
    (s, unit)
}

fn clock(f: &str, t: OffsetDateTime) -> String {
    if f == "date" {
        let d = ["Chủ nhật", "Thứ hai", "Thứ ba", "Thứ tư", "Thứ năm", "Thứ sáu", "Thứ bảy"][t.weekday().number_days_from_sunday() as usize];
        return format!("{d}, {:02}/{:02}", t.day(), u8::from(t.month()));
    }
    f.replace("HH", &format!("{:02}", t.hour())).replace("mm", &format!("{:02}", t.minute())).replace("ss", &format!("{:02}", t.second()))
}

/// Áp độ sáng rồi xoay theo chiều kim đồng hồ, trả về RGB sẵn sàng để nén.
pub fn finish(p: &Pixmap, brightness: u32, rotate: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let (ow, oh) = if rotate % 180 == 90 { (h, w) } else { (w, h) };
    let b = brightness.min(100);
    let src = p.data();
    let mut out = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = match rotate { 90 => (y, h - 1 - x), 180 => (w - 1 - x, h - 1 - y), 270 => (w - 1 - y, x), _ => (x, y) };
            let i = (sy * w + sx) * 4;
            out.extend(src[i..i + 3].iter().map(|v| (*v as u32 * b / 100) as u8));
        }
    }
    (out, ow as u32, oh as u32)
}

/// JPEG baseline 4:2:0, giảm chất lượng tới khi vừa giới hạn của thiết bị.
pub fn jpeg(rgb: &[u8], w: u32, h: u32, max: usize) -> Vec<u8> {
    let mut q = 92u8;
    loop {
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, q);
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
        let ok = e.encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).is_ok();
        if !ok || out.len() <= max || q <= 12 {
            return out;
        }
        q -= 8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_maps_corners() {
        let mut p = Pixmap::new(3, 2).unwrap();
        p.data_mut()[0..4].copy_from_slice(&[200, 100, 50, 255]);
        let at = |r| {
            let (o, w, h) = finish(&p, 50, r);
            (o.chunks(3).position(|c| c == [100, 50, 25]).unwrap(), w, h)
        };
        assert_eq!(at(0), (0, 3, 2));
        assert_eq!(at(90), (1, 2, 3));
        assert_eq!(at(180), (5, 3, 2));
        assert_eq!(at(270), (4, 2, 3));
    }

    /// Xuất ảnh để xem bằng mắt: LEOPARD_SNAP=<thư mục> cargo test snapshots
    #[test]
    fn snapshots() {
        let dir = std::env::temp_dir().join(format!("leopard-snap-{}", std::process::id()));
        let store = Store::open(dir.clone()).unwrap();
        let mut stats = Stats::sample();
        stats.now.insert("gpu.temp".into(), 91.0);
        let mut r = Renderer::new(store.clone());
        let now = time::macros::datetime!(2026-12-27 21:05:09 UTC);
        let v = View { stats: &stats, smooth: &stats.now, fahrenheit: false, now, secs: 0.0, alert: Some("GPU") };
        let calm = View { alert: None, ..v };
        let cockpit = store.theme("cockpit").unwrap();
        let hot = r.draw(&cockpit, &v, 320, 240).unwrap();
        // Dải cảnh báo đỏ ở đáy, và chỉ có khi đang báo.
        let at = |p: &Pixmap| { let c = p.pixel(4, 236).unwrap(); (c.red(), c.green()) };
        assert_eq!(at(&hot), (196, 38));
        let plain = r.draw(&cockpit, &calm, 320, 240).unwrap();
        assert_ne!(at(&plain), (196, 38));
        let mut mid = r.draw(&store.theme("clock").unwrap(), &calm, 320, 240).unwrap();
        crossfade(&mut mid, &plain, 0.25);
        if let Ok(out) = std::env::var("LEOPARD_SNAP") {
            for (n, p) in [("hot", &hot), ("plain", &plain), ("fade", &mid)] {
                p.save_png(std::path::Path::new(&out).join(format!("snap-{n}.png"))).unwrap();
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn values() {
        assert_eq!(format_value("cpu.temp", Some(50.0), true), ("122".into(), "°F"));
        assert_eq!(format_value("cpu.clock", Some(5200.0), false), ("5.20".into(), "GHz"));
        assert_eq!(format_value("gpu.load", None, false), ("--".into(), "%"));
    }

    #[test]
    fn jpeg_is_baseline_420_and_fits() {
        let mut x = 1u32;
        let noise: Vec<u8> = (0..320 * 240 * 3).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as u8 }).collect();
        let j = jpeg(&noise, 320, 240, 40 * 1024);
        assert!(j.len() <= 40 * 1024, "{}", j.len());
        let sof = j.windows(2).position(|w| w == [0xFF, 0xC0]).expect("SOF0 = baseline");
        assert_eq!(j[sof + 11], 0x22);
        assert!(j.ends_with(&[0xFF, 0xD9]));
    }
}
