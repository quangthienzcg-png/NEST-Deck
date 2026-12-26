use serde::{Deserialize, Serialize};
use std::{fs, io, path::{Path, PathBuf}};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Background {
    /// color | gradient | image | video
    pub kind: String,
    pub color: String,
    pub color2: String,
    pub media: String,
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
    pub dim: f32,
}
impl Default for Background {
    fn default() -> Self {
        Self { kind: "color".into(), color: "#000000".into(), color2: "#000000".into(), media: String::new(), zoom: 1.0, x: 0.0, y: 0.0, dim: 0.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Widget {
    pub id: String,
    /// text | value | ring | bar | spark | clock
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub metric: String,
    pub text: String,
    pub color: String,
    pub track: String,
    pub font: String,
    pub size: f32,
    pub align: String,
    /// Chuyển dần sang đỏ khi nhiệt độ cao.
    pub heat: bool,
}
impl Default for Widget {
    fn default() -> Self {
        Self { id: String::new(), kind: "text".into(), x: 0.0, y: 0.0, w: 80.0, h: 30.0, metric: "cpu.load".into(), text: String::new(), color: "#ffffff".into(), track: "#333333".into(), font: "bahnschrift".into(), size: 24.0, align: "left".into(), heat: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub background: Background,
    pub widgets: Vec<Widget>,
}

/// Tự đổi theo tình huống. Theme rỗng nghĩa là giữ nguyên theme đang chọn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Auto {
    pub enabled: bool,
    pub heavy_theme: String,
    /// Ngưỡng % tải GPU; ngưỡng CPU cao hơn 20 điểm.
    pub heavy_load: u32,
    pub away_theme: String,
    pub away_minutes: u32,
    pub night: bool,
    pub night_from: u8,
    pub night_to: u8,
    pub night_brightness: u32,
    /// keep | dim | off, cho đèn bo mạch và card
    pub night_lights: String,
    pub away_lights: String,
    pub alert: bool,
    pub alert_temp: u32,
}
impl Default for Auto {
    fn default() -> Self {
        Self { enabled: true, heavy_theme: "cockpit".into(), heavy_load: 50, away_theme: "clock".into(), away_minutes: 5, night: false, night_from: 23, night_to: 7, night_brightness: 35, night_lights: "off".into(), away_lights: "keep".into(), alert: true, alert_temp: 88 }
    }
}

/// Màn số trên vỏ DeepCool CH270.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaseScreen {
    pub enabled: bool,
    /// auto | cpu | gpu
    pub mode: String,
    pub seconds: u32,
}
impl Default for CaseScreen {
    fn default() -> Self {
        Self { enabled: false, mode: "auto".into(), seconds: 6 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Zone {
    /// off | solid | breathe | cycle | wave | heat
    pub mode: String,
    pub color: String,
    pub brightness: u32,
    pub speed: u32,
}
impl Default for Zone {
    fn default() -> Self {
        Self { mode: "solid".into(), color: "#00fff9".into(), brightness: 100, speed: 5 }
    }
}

/// Đèn bo mạch và các cổng RGB trên bo.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Lights {
    pub enabled: bool,
    pub each: bool,
    pub all: Zone,
    pub zones: std::collections::BTreeMap<String, Zone>,
}
impl Lights {
    pub fn zone(&self, name: &str) -> &Zone {
        self.each.then(|| self.zones.get(name)).flatten().unwrap_or(&self.all)
    }
    /// Bản đã giảm hoặc tắt theo luật `keep | dim | off`.
    pub fn under(&self, rule: &str) -> Self {
        let mut l = self.clone();
        for z in std::iter::once(&mut l.all).chain(l.zones.values_mut()) {
            match rule {
                "off" => z.mode = "off".into(),
                "dim" => z.brightness = (z.brightness / 4).max(3),
                _ => {}
            }
        }
        l
    }
    pub fn uses_heat(&self) -> bool {
        self.all.mode == "heat" || (self.each && self.zones.values().any(|z| z.mode == "heat"))
    }
}

/// Mức card đã được người dùng xác nhận.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct GpuTune {
    /// stock | quiet | fast | custom
    pub profile: String,
    pub level: crate::tune::Level,
}
impl Default for GpuTune {
    fn default() -> Self {
        Self { profile: "stock".into(), level: Default::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Fans {
    pub enabled: bool,
    /// quiet | balanced | cool | custom
    pub mode: String,
    /// % ở 40, 60, 75, 88 độ, dùng khi `mode` là custom.
    pub curve: [u32; 4],
}
impl Default for Fans {
    fn default() -> Self {
        Self { enabled: false, mode: "balanced".into(), curve: [45, 60, 80, 100] }
    }
}
impl Fans {
    pub fn points(&self) -> [u32; 4] {
        match self.mode.as_str() {
            "quiet" => [40, 45, 65, 100],
            "cool" => [60, 75, 90, 100],
            "custom" => self.curve,
            _ => [45, 60, 80, 100],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub gpu: GpuTune,
    pub fans: Fans,
    pub theme_id: String,
    pub brightness: u32,
    pub rotate: u32,
    pub fahrenheit: bool,
    pub auto: Auto,
    pub case_screen: CaseScreen,
    pub lights: Lights,
}
impl Default for Settings {
    fn default() -> Self {
        Self { gpu: GpuTune::default(), fans: Fans::default(), theme_id: "dual".into(), brightness: 100, rotate: 0, fahrenheit: false, auto: Auto::default(), case_screen: CaseScreen::default(), lights: Lights::default() }
    }
}

/// Dữ liệu nằm cạnh file exe, nên cả thư mục chép đi đâu cũng chạy được.
#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}
impl Store {
    pub fn open(root: PathBuf) -> io::Result<Self> {
        for d in ["themes", "media"] {
            fs::create_dir_all(root.join(d))?;
        }
        let s = Self { root };
        // Mỗi mẫu chỉ được tạo một lần, để người dùng xoá thì không mọc lại.
        // Bản đầu ghi file rỗng sau khi tạo bốn mẫu gốc.
        let seeded = s.root.join("themes").join(".seeded");
        let had = match fs::read_to_string(&seeded) {
            Ok(x) if x.is_empty() => "dual focus trend clock".to_string(),
            Ok(x) => x,
            Err(_) => String::new(),
        };
        let all = builtin();
        for t in all.iter().filter(|t| !had.split(' ').any(|h| h == t.id)) {
            s.save_theme(t)?;
        }
        fs::write(seeded, all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(" "))?;
        Ok(s)
    }
    pub fn media(&self, name: &str) -> PathBuf {
        self.root.join("media").join(safe(name))
    }
    fn theme_path(&self, id: &str) -> PathBuf {
        self.root.join("themes").join(format!("{}.json", safe(id)))
    }
    pub fn settings(&self) -> Settings {
        read(&self.root.join("settings.json")).unwrap_or_default()
    }
    pub fn save_settings(&self, s: &Settings) -> io::Result<()> {
        write(&self.root.join("settings.json"), s)
    }
    pub fn themes(&self) -> Vec<Theme> {
        let mut v: Vec<Theme> = fs::read_dir(self.root.join("themes"))
            .into_iter().flatten().flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| read(&e.path()))
            .collect();
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        v
    }
    pub fn theme(&self, id: &str) -> Option<Theme> {
        read(&self.theme_path(id))
    }
    pub fn save_theme(&self, t: &Theme) -> io::Result<()> {
        write(&self.theme_path(&t.id), t)
    }
    pub fn delete_theme(&self, id: &str) -> io::Result<()> {
        fs::remove_file(self.theme_path(id))
    }
}

/// Bỏ mọi ký tự có thể thoát khỏi thư mục dữ liệu.
fn safe(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    s.replace("..", "_")
}
fn read<T: for<'a> Deserialize<'a>>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}
fn write<T: Serialize>(p: &Path, v: &T) -> io::Result<()> {
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    fs::rename(tmp, p)
}

fn builtin() -> Vec<Theme> {
    serde_json::from_str(include_str!("themes.json")).expect("themes.json hợp lệ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_rules() {
        let mut l = Lights { each: true, ..Default::default() };
        l.zones.insert("gpu".into(), Zone::default());
        assert_eq!(l.under("keep"), l);
        assert_eq!((l.under("dim").all.brightness, l.under("dim").zone("gpu").brightness), (25, 25));
        assert_eq!((l.under("off").all.mode.as_str(), l.under("off").zone("gpu").mode.as_str()), ("off", "off"));
    }

    #[test]
    fn builtin_themes_fit_canvas() {
        for t in builtin() {
            for w in &t.widgets {
                assert!(w.x >= 0.0 && w.y >= 0.0 && w.x + w.w <= 320.0 && w.y + w.h <= 240.0, "{} / {}", t.id, w.id);
            }
        }
    }
    #[test]
    fn names_cannot_escape() {
        assert_eq!(safe("../../a\\b:c"), "____a_b_c");
        assert!(!safe("....//x").contains(".."));
    }
}
