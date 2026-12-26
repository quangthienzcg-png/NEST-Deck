#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cpu;
mod director;
mod engine;
mod gpu_light;
mod media;
mod model;
mod protocol;
mod render;
mod rig;
mod sensors;
mod tune;

use engine::{Engine, Showing, Status};
use model::{Settings, Store, Theme};
use serde::Serialize;
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::Arc};
use tauri::{ipc::Response, menu::{Menu, MenuItem}, window::{Effect, EffectsBuilder}, tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent}, AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;

type Eng<'a> = State<'a, Arc<Engine>>;
type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
struct Boot {
    settings: Settings,
    themes: Vec<Theme>,
    theme: Theme,
    autostart: bool,
    cpu_sensor: bool,
    legacy_found: bool,
}

#[derive(Serialize)]
struct Live {
    status: Status,
    stats: BTreeMap<String, f32>,
    bridge: bool,
    showing: Showing,
    rig: rig::RigStatus,
    tune: engine::TuneStatus,
}

#[tauri::command]
fn boot(app: AppHandle, e: Eng) -> Boot {
    Boot {
        settings: e.settings(),
        themes: e.store.themes(),
        theme: e.theme(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        cpu_sensor: cpu::installed(),
        legacy_found: !legacy().is_empty(),
    }
}

#[tauri::command]
fn live(e: Eng) -> Live {
    let s = e.stats();
    Live { status: e.status(), stats: s.now, bridge: s.bridge, showing: e.showing(), rig: e.rig(), tune: e.tune() }
}

/// 8 byte số thứ tự + JPEG; chỉ có số thứ tự nếu giao diện đã có khung này.
#[tauri::command]
fn preview(e: Eng, seen: u64) -> Response {
    let (seq, jpeg) = e.preview();
    let mut v = seq.to_le_bytes().to_vec();
    if seq != seen {
        v.extend(jpeg.iter());
    }
    Response::new(v)
}

#[tauri::command]
async fn thumb(e: Eng<'_>, theme: Theme) -> Res<Response> {
    let mut r = render::Renderer::new(e.store.clone());
    let now = time::OffsetDateTime::now_local().map_err(err)?;
    let stats = sensors::Stats::sample();
    let secs = r.brightest(&theme.background);
    let view = render::View { stats: &stats, smooth: &stats.now, fahrenheit: e.settings().fahrenheit, now, secs, alert: None };
    let px = r.draw(&theme, &view, 320, 240).ok_or("Không vẽ được")?;
    let (rgb, w, h) = render::finish(&px, 100, 0);
    Ok(Response::new(render::jpeg(&rgb, w, h, usize::MAX)))
}

#[tauri::command]
fn apply_theme(e: Eng, theme: Theme) {
    e.set_theme(theme);
}

#[tauri::command]
fn save_theme(e: Eng, theme: Theme) -> Res<()> {
    e.store.save_theme(&theme).map_err(err)
}

#[tauri::command]
fn select_theme(e: Eng, id: String) -> Res<Theme> {
    let t = e.store.theme(&id).ok_or("Không đọc được theme này")?;
    let s = Settings { theme_id: id, ..e.settings() };
    e.store.save_settings(&s).map_err(err)?;
    e.set_settings(s);
    e.set_theme(t.clone());
    Ok(t)
}

#[tauri::command]
fn delete_theme(e: Eng, id: String) -> Res<()> {
    e.store.delete_theme(&id).map_err(err)
}

#[tauri::command]
fn set_settings(e: Eng, settings: Settings) -> Res<Settings> {
    // Mức của card chỉ đổi qua try_gpu và settle_gpu.
    e.update_settings(|s| *s = Settings { gpu: s.gpu.clone(), ..settings }).map_err(err)?;
    Ok(e.settings())
}

#[tauri::command]
fn try_gpu(e: Eng, tune: model::GpuTune) -> Res<()> {
    e.try_gpu(tune).map_err(err)
}
#[tauri::command]
fn settle_gpu(e: Eng, keep: bool) -> Res<()> {
    e.settle_gpu(keep).map_err(err)
}

/// Cài hoặc gỡ dịch vụ phần cứng, trả về trạng thái sau đó.
#[tauri::command]
async fn set_cpu_sensor(on: bool) -> Res<bool> {
    tauri::async_runtime::spawn_blocking(move || cpu::setup(on)).await.map_err(err)??;
    Ok(cpu::installed())
}

/// Dừng dịch vụ iGame để app này giữ được đèn card.
#[tauri::command]
async fn stop_igame() -> Res<()> {
    tauri::async_runtime::spawn_blocking(|| cpu::elevate("--igame-off", "Không dừng được dịch vụ iGame.")).await.map_err(err)?
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    let a = app.autolaunch();
    if on { a.enable() } else { a.disable() }.map_err(err)?;
    a.is_enabled().map_err(err)
}

#[tauri::command]
async fn import_media(e: Eng<'_>, path: String) -> Res<(String, String)> {
    let store = e.store.clone();
    tauri::async_runtime::spawn_blocking(move || media::import(&store, Path::new(&path))).await.map_err(err)?
}

/// Theme 320×240 người dùng tự tạo trong app gốc: (id, tên, file media).
fn legacy() -> Vec<(String, String, PathBuf)> {
    let Some(root) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Jungle_Leopard_Display")) else { return vec![] };
    std::fs::read_dir(root.join("themes")).into_iter().flatten().flatten().filter_map(|f| {
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(f.path()).ok()?).ok()?;
        if j["deviceWidth"] != 320 || j["deviceHeight"] != 240 {
            return None;
        }
        let src = j["bgConfig"]["src"].as_str().or_else(|| {
            j["children"].as_array()?.iter().find_map(|c| c["children"]["media"][0].as_str())
        })?;
        let file = root.join(src);
        file.exists().then(|| (j["id"].as_str().unwrap_or("cu").to_string(), j["label"].as_str().unwrap_or("Theme cũ").to_string(), file))
    }).collect()
}

#[tauri::command]
async fn import_legacy(e: Eng<'_>) -> Res<Vec<Theme>> {
    let store = e.store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = vec![];
        for (id, name, file) in legacy() {
            let id = format!("cu-{id}");
            if store.theme(&id).is_some() {
                continue;
            }
            let (kind, media) = media::import(&store, &file).map_err(|x| format!("{name}: {x}"))?;
            let t = Theme { id, name, background: model::Background { kind, media, ..Default::default() }, widgets: vec![] };
            store.save_theme(&t).map_err(err)?;
            out.push(t);
        }
        Ok(out)
    }).await.map_err(err)?
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let r = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("NEST-Deck").inner_size(1180.0, 740.0).min_inner_size(980.0, 640.0).decorations(false).transparent(true)
        // Kính mờ của Windows nằm sau thanh bên; máy tắt hiệu ứng thì màu nền thay chỗ.
        .effects(EffectsBuilder::new().effect(Effect::Acrylic).build())
        .center().build().map(|w| {
            let app = app.clone();
            w.on_window_event(move |ev| {
                let e = app.state::<Arc<Engine>>();
                match ev {
                    WindowEvent::Focused(on) => e.set_editing(*on),
                    WindowEvent::Destroyed => e.set_editing(false),
                    _ => {}
                }
            });
        });
    if let Err(e) = r {
        eprintln!("Không mở được cửa sổ: {e}");
    }
}

/// Thư mục app bị dời đi chỗ khác: trỏ lại mục mở cùng Windows về đây.
fn fix_autostart(app: &AppHandle) {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (w(r"Software\Microsoft\Windows\CurrentVersion\Run"), w(&app.package_info().name));
    let (mut buf, mut n) = ([0u16; 600], 1200u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
    if r == 0 && target_gone(&String::from_utf16_lossy(&buf[..(n as usize / 2).min(600)])) {
        let _ = app.autolaunch().enable();
    }
}

/// File trong `"C:\...\app.exe" --hidden` không còn. Bản sao còn sống ở nơi khác thì không giành.
fn target_gone(run: &str) -> bool {
    run.split('"').nth(1).is_some_and(|p| !std::path::Path::new(p).exists())
}

/// Bộ cài PawnIO và ffmpeg đi cùng app.
pub fn extras() -> PathBuf {
    data_dir().with_file_name("Kem theo")
}

fn data_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("data"))).unwrap_or_else(|| "data".into())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--sensor-service") => return cpu::run_service(),
        Some("--sensor-install") => std::process::exit(cpu::install().is_err() as i32),
        Some("--igame-off") => std::process::exit(gpu_light::igame_off().is_err() as i32),
        Some("--sensor-remove") => std::process::exit(cpu::remove().is_err() as i32),
        _ => {}
    }
    let hidden = args.iter().any(|a| a == "--hidden");
    let store = Store::open(data_dir()).expect("không tạo được thư mục data cạnh file chạy");
    let engine = Engine::new(store);
    let e = engine.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .plugin(tauri_plugin_dialog::init())
        .manage(engine)
        .invoke_handler(tauri::generate_handler![boot, live, preview, thumb, apply_theme, save_theme, select_theme, delete_theme, set_settings, try_gpu, settle_gpu, set_cpu_sensor, stop_igame, set_autostart, import_media, import_legacy])
        .setup(move |app| {
            // Chỉ bản đang giữ quyền chạy duy nhất mới được mở cổng nối tiếp.
            e.start();
            fix_autostart(app.handle());
            let open = MenuItem::with_id(app, "open", "Mở NEST-Deck", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().ok_or("thiếu icon")?.clone())
                .tooltip("NEST-Deck")
                .menu(&Menu::with_items(app, &[&open, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "open" => show(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show(tray.app_handle());
                    }
                })
                .build(app)?;
            if !hidden {
                show(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("không khởi động được Tauri")
        .run(|app, ev| match ev {
            // Đóng cửa sổ chỉ giải phóng giao diện; màn hình vẫn chạy ở khay hệ thống.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            RunEvent::Exit => {
                app.state::<Arc<Engine>>().shutdown();
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn autostart_only_moves_when_target_is_gone() {
        let me = std::env::current_exe().unwrap();
        assert!(!super::target_gone(&format!("\"{}\" --hidden", me.display())));
        assert!(super::target_gone(r#""C:\khong co\NEST-Deck.exe" --hidden"#));
        assert!(!super::target_gone(""));
    }
}
