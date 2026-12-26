//! Nhập ảnh/video. Video được giải mã một lần rồi lưu thành chuỗi JPEG nhỏ:
//! màn hình chỉ 320×240 nên không cần giải mã 4K liên tục.

use crate::{model::Store, sensors::VENDOR_ROOT};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::{fs::{self, File}, hash::{DefaultHasher, Hash, Hasher}, io::{Read, Seek, SeekFrom}, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command};

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Serialize, Deserialize)]
struct Index {
    fps: f32,
    /// Vị trí bắt đầu từng ảnh, cộng một mốc cuối file.
    offsets: Vec<u64>,
}

pub struct Player {
    file: File,
    index: Index,
}
impl Player {
    pub fn open(path: &Path) -> Option<Self> {
        let index: Index = serde_json::from_slice(&fs::read(path.with_extension("json")).ok()?).ok()?;
        (index.offsets.len() > 1 && index.fps > 0.0).then_some(())?;
        Some(Self { file: File::open(path).ok()?, index })
    }
    pub fn fps(&self) -> f32 {
        self.index.fps
    }
    pub fn len(&self) -> usize {
        self.index.offsets.len() - 1
    }
    pub fn frame_at(&self, secs: f64) -> usize {
        (secs * self.index.fps as f64) as usize % self.len()
    }
    pub fn read(&mut self, i: usize) -> Option<RgbImage> {
        let (a, b) = (*self.index.offsets.get(i)?, *self.index.offsets.get(i + 1)?);
        self.file.seek(SeekFrom::Start(a)).ok()?;
        let mut buf = vec![0; b.checked_sub(a)? as usize];
        self.file.read_exact(&mut buf).ok()?;
        Some(image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg).ok()?.into_rgb8())
    }
}

fn ffmpeg() -> Option<PathBuf> {
    // Bản kèm theo đi trước, app gốc chỉ là đường lùi.
    let ours = crate::extras().join("ffmpeg.exe");
    let vendor = Path::new(VENDOR_ROOT).join(r"app.asar.unpacked\node_modules\@ffmpeg-installer\win32-x64\ffmpeg.exe");
    [ours, vendor].into_iter().find(|p| p.exists()).or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("ffmpeg.exe")).find(|p| p.exists())
    })
}

/// Trả về (loại nền, tên file trong thư mục media).
pub fn import(store: &Store, src: &Path) -> Result<(String, String), String> {
    let meta = fs::metadata(src).map_err(|e| format!("Không mở được file: {e}"))?;
    let mut h = DefaultHasher::new();
    (src, meta.len(), meta.modified().ok()).hash(&mut h);
    let id = format!("{:016x}", h.finish());
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["png", "jpg", "jpeg", "webp", "bmp"].contains(&ext.as_str()) {
        let name = format!("{id}.png");
        let img = image::open(src).map_err(|e| format!("Ảnh không đọc được: {e}"))?;
        let img = if img.width().max(img.height()) > 1280 { img.resize(1280, 1280, image::imageops::FilterType::Lanczos3) } else { img };
        img.to_rgb8().save(store.media(&name)).map_err(|e| e.to_string())?;
        return Ok(("image".into(), name));
    }
    let name = format!("{id}.mjpeg");
    let out = store.media(&name);
    if Player::open(&out).is_none() {
        transcode(src, &out)?;
    }
    Ok(("video".into(), name))
}

fn transcode(src: &Path, out: &Path) -> Result<(), String> {
    let ff = ffmpeg().ok_or("Thiếu ffmpeg.exe trong thư mục \"Kem theo\" cạnh app, nên chưa nhập được video.")?;
    let run = |args: &[&std::ffi::OsStr]| Command::new(&ff).args(args).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string());
    let probe = run(&["-hide_banner".as_ref(), "-i".as_ref(), src.as_os_str()])?;
    let fps = parse_fps(&String::from_utf8_lossy(&probe.stderr)).unwrap_or(30.0).clamp(1.0, 30.0);
    let tmp = out.with_extension("part");
    let (rate, filter) = (format!("{fps}"), "scale=w='if(gte(iw,ih),-2,min(480,iw))':h='if(gte(iw,ih),min(480,ih),-2)'");
    let r = run(&["-v".as_ref(), "error".as_ref(), "-nostdin".as_ref(), "-y".as_ref(), "-t".as_ref(), "600".as_ref(), "-i".as_ref(), src.as_os_str(), "-an".as_ref(), "-r".as_ref(), rate.as_ref(), "-vf".as_ref(), filter.as_ref(), "-pix_fmt".as_ref(), "yuvj420p".as_ref(), "-q:v".as_ref(), "3".as_ref(), "-f".as_ref(), "mjpeg".as_ref(), tmp.as_os_str()])?;
    let data = fs::read(&tmp).unwrap_or_default();
    let offsets = split(&data);
    if !r.status.success() || offsets.len() < 2 {
        let _ = fs::remove_file(&tmp);
        let e = String::from_utf8_lossy(&r.stderr);
        return Err(format!("Không chuyển được video: {}", e.lines().last().unwrap_or("không có khung hình nào")));
    }
    fs::rename(&tmp, out).map_err(|e| e.to_string())?;
    fs::write(out.with_extension("json"), serde_json::to_vec(&Index { fps, offsets }).unwrap()).map_err(|e| e.to_string())
}

fn parse_fps(info: &str) -> Option<f32> {
    let line = info.lines().find(|l| l.contains("Video:"))?;
    line.split(", ").find_map(|p| p.trim().strip_suffix(" fps")?.parse().ok())
}

/// Ranh giới giữa hai ảnh là FFD9 rồi FFD8FF; trong dữ liệu nén FF luôn đi với 00.
fn split(d: &[u8]) -> Vec<u64> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return vec![];
    }
    let mut v = vec![0];
    v.extend(d.windows(5).enumerate().filter(|(_, w)| *w == [0xFF, 0xD9, 0xFF, 0xD8, 0xFF]).map(|(i, _)| i as u64 + 2));
    v.push(d.len() as u64);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fps_and_split() {
        assert_eq!(parse_fps("  Stream #0:0: Video: h264 (High), yuv420p, 1080x1350, 809 kb/s, 29.77 fps, 30 tbr"), Some(29.77));
        assert_eq!(split(&[0xFF, 0xD8, 0xFF, 1, 0xFF, 0xD9, 0xFF, 0xD8, 0xFF, 2, 0xFF, 0xD9]), [0, 6, 12]);
    }
}
