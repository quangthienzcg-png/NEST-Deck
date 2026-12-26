//! Quyết định màn hình nên hiện gì theo tình trạng máy. Phần quyết định là
//! hàm thuần, tách khỏi việc hỏi Windows để kiểm thử được.

use crate::{model::Auto, sensors::Stats};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scene {
    #[default]
    Normal,
    Heavy,
    Away,
}
impl Scene {
    pub fn name(self) -> &'static str {
        match self { Scene::Normal => "normal", Scene::Heavy => "heavy", Scene::Away => "away" }
    }
}

/// Mỗi giây một mẫu.
#[derive(Default, Clone, Copy)]
pub struct Sample {
    pub cpu: f32,
    pub gpu: f32,
    pub game: bool,
    pub idle_secs: u32,
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
}
impl Sample {
    pub fn take(s: &Stats) -> Self {
        let g = |k| s.get(k);
        Self { cpu: g("cpu.load").unwrap_or(0.0), gpu: g("gpu.load").unwrap_or(0.0), game: exclusive_game(), idle_secs: idle_secs(), cpu_temp: g("cpu.temp"), gpu_temp: g("gpu.temp") }
    }
}

#[derive(Default)]
pub struct Director {
    busy: u32,
    calm: u32,
    heavy: bool,
    hot: [u32; 2],
    alarm: [bool; 2],
}

const ENTER: u32 = 5;
const LEAVE: u32 = 12;

impl Director {
    /// Cần vài giây liên tục mới đổi cảnh, để một cú giật tải không làm màn nhấp nháy.
    pub fn step(&mut self, s: Sample, a: &Auto) -> (Scene, Option<String>) {
        let gpu = a.heavy_load as f32;
        let cpu = (gpu + 20.0).min(95.0);
        if s.game || s.gpu >= gpu || s.cpu >= cpu {
            self.busy += 1;
            self.calm = 0;
        } else if s.gpu < gpu * 0.7 && s.cpu < cpu * 0.7 {
            self.calm += 1;
            self.busy = 0;
        }
        if self.busy >= ENTER { self.heavy = true }
        if self.calm >= LEAVE { self.heavy = false }

        let mut alert = None;
        for (i, (name, t)) in [("CPU", s.cpu_temp), ("GPU", s.gpu_temp)].into_iter().enumerate() {
            let t = t.unwrap_or(0.0);
            let limit = a.alert_temp as f32;
            self.hot[i] = if t >= limit { self.hot[i] + 1 } else { 0 };
            if self.hot[i] >= 3 { self.alarm[i] = true }
            if t < limit - 5.0 { self.alarm[i] = false }
            if a.alert && self.alarm[i] && alert.is_none() {
                alert = Some(name.to_string());
            }
        }
        let scene = if !a.enabled {
            Scene::Normal
        } else if self.heavy {
            Scene::Heavy
        } else if s.idle_secs >= a.away_minutes.max(1) * 60 {
            Scene::Away
        } else {
            Scene::Normal
        };
        (scene, alert)
    }
}

/// Khoảng đêm có thể vắt qua nửa đêm (23 → 7).
pub fn is_night(hour: u8, from: u8, to: u8) -> bool {
    if from <= to { (from..to).contains(&hour) } else { hour >= from || hour < to }
}

fn idle_secs() -> u32 {
    use windows_sys::Win32::{System::SystemInformation::GetTickCount, UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}};
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { if GetLastInputInfo(&mut i) == 0 { 0 } else { GetTickCount().wrapping_sub(i.dwTime) / 1000 } }
}

fn exclusive_game() -> bool {
    use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    let mut s = 0;
    unsafe { SHQueryUserNotificationState(&mut s) >= 0 && s == QUNS_RUNNING_D3D_FULL_SCREEN }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(d: &mut Director, s: Sample, n: u32, a: &Auto) -> (Scene, Option<String>) {
        (0..n).map(|_| d.step(s, a)).last().unwrap()
    }

    #[test]
    fn scenes_need_sustained_change() {
        let (a, mut d) = (Auto::default(), Director::default());
        let busy = Sample { gpu: 90.0, ..Default::default() };
        let calm = Sample::default();
        assert_eq!(run(&mut d, busy, 4, &a).0, Scene::Normal);
        assert_eq!(run(&mut d, busy, 1, &a).0, Scene::Heavy);
        assert_eq!(run(&mut d, calm, 11, &a).0, Scene::Heavy);
        assert_eq!(run(&mut d, calm, 1, &a).0, Scene::Normal);
        let away = Sample { idle_secs: 300, ..calm };
        assert_eq!(d.step(away, &a).0, Scene::Away);
        assert_eq!(run(&mut d, Sample { idle_secs: 300, ..busy }, 5, &a).0, Scene::Heavy);
        assert_eq!(d.step(away, &Auto { enabled: false, ..a }).0, Scene::Normal);
    }

    #[test]
    fn heat_alarm_has_hysteresis() {
        let (a, mut d) = (Auto { alert_temp: 85, ..Auto::default() }, Director::default());
        let t = |v| Sample { gpu_temp: Some(v), ..Default::default() };
        assert_eq!(run(&mut d, t(86.0), 2, &a).1, None);
        assert_eq!(run(&mut d, t(86.0), 1, &a).1.as_deref(), Some("GPU"));
        assert_eq!(run(&mut d, t(82.0), 5, &a).1.as_deref(), Some("GPU"));
        assert_eq!(run(&mut d, t(79.0), 1, &a).1, None);
    }

    #[test]
    fn night_wraps_midnight() {
        assert!(is_night(23, 23, 7) && is_night(3, 23, 7) && !is_night(7, 23, 7) && !is_night(12, 23, 7));
        assert!(is_night(2, 1, 5) && !is_night(5, 1, 5));
    }
}
