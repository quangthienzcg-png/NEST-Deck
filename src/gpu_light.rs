//! Đèn card đồ hoạ Colorful: chip ở địa chỉ I2C 0x61, cổng 1, gọi qua NVAPI.
//! Khung lệnh: `AA EF`, lệnh, dữ liệu, tổng 16 bit của mọi byte trước đó (LE).
//!
//! I2C của card còn nối với thứ khác, nên chỉ nói chuyện với card Colorful, chỉ
//! ở địa chỉ này, và chỉ đổi màu sau khi chip trả lời đúng khung.

use crate::model::Zone;
use std::{ffi::c_void, ptr::{null, null_mut}, thread, time::Duration};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// Dịch vụ của iGame Center gửi lại màu của nó liên tục, app khác không giữ nổi đèn.
const IGAME: &str = "iGameCenterService";

/// (đang chạy, tự chạy cùng Windows)
pub fn igame() -> (bool, bool) {
    use windows_service::{service::{ServiceAccess, ServiceStartType, ServiceState}, service_manager::{ServiceManager, ServiceManagerAccess}};
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|m| m.open_service(IGAME, ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG))
        .and_then(|s| Ok((s.query_status()?.current_state != ServiceState::Stopped, s.query_config()?.start_type == ServiceStartType::AutoStart)))
        .unwrap_or_default()
}

/// Dừng dịch vụ iGame và thôi tự chạy cùng Windows. Cần quyền quản trị; không gỡ gì.
pub fn igame_off() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::windows::process::CommandExt;
    let sc = std::path::Path::new(&std::env::var("SystemRoot")?).join(r"System32\sc.exe");
    let run = |args: &[&str]| std::process::Command::new(&sc).args(args).creation_flags(0x0800_0000).status();
    if !run(&["config", IGAME, "start=", "demand"])?.success() {
        return Err("sc config".into());
    }
    run(&["stop", IGAME])?;
    for _ in 0..100 {
        if !igame().0 {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err("dịch vụ không chịu dừng".into())
}

const COLORFUL: u32 = 0x7377;
const ADDRESS: u8 = 0x61;

/// NV_I2C_INFO phiên bản 3.
#[repr(C)]
struct I2c {
    version: u32,
    display: u32,
    ddc: u8,
    address: u8,
    register: *const u8,
    register_size: u32,
    data: *mut u8,
    size: u32,
    speed: u32,
    speed_khz: u32,
    port: u8,
    port_set: u32,
}

type Gpu = *mut c_void;
type Transfer = unsafe extern "C" fn(Gpu, *mut I2c, *mut u32) -> i32;

pub struct GpuLight {
    gpu: Gpu,
    write: Transfer,
    read: Transfer,
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut v = vec![0xAA, 0xEF];
    v.extend_from_slice(body);
    let sum: u16 = v.iter().map(|b| *b as u16).sum();
    v.extend_from_slice(&sum.to_le_bytes());
    v
}

/// Chip trả lời `AA EF 81`, ba byte dữ liệu, tổng kiểm; thứ khác không phải nó.
fn is_reply(r: &[u8]) -> bool {
    r.len() >= 8 && r[..3] == [0xAA, 0xEF, 0x81] && frame(&r[2..6]) == r[..8]
}

/// `color` đã tính sẵn cho kiểu theo nhiệt độ.
fn command(z: &Zone, color: [u8; 3]) -> Vec<u8> {
    let bright = (z.brightness.min(100) * 255 / 100) as u8;
    let [r, g, b] = color;
    // Chip có năm mức, cài đặt có mười.
    let speed = z.speed.min(9) as u8 / 2;
    match z.mode.as_str() {
        "off" => frame(&[0x12, 3, 0]),
        "breathe" => {
            // Khung này không có chỗ cho độ sáng nên làm tối thẳng vào màu.
            let [r, g, b] = color.map(|c| (c as u32 * z.brightness.min(100) / 100) as u8);
            let t = [[2, 3, 2, 3], [1, 2, 1, 2], [1, 1, 1, 1], [3, 2, 3, 2], [2, 1, 2, 1]][speed as usize];
            frame(&[0x12, 3, 2, r, g, b, 0, 0xFF, 0x78, 0, 0x78, 0, t[0], t[1], t[2], t[3]])
        }
        "cycle" | "wave" => frame(&[0x12, 3, 3, 0, 0, 0x68, 1, bright, 1, 7 - speed, 0]),
        _ => frame(&[0x12, 3, 1, bright, r, g, b]),
    }
}

impl GpuLight {
    /// `Ok(None)` khi máy không có card Colorful hoặc chip không trả lời.
    pub fn open() -> Result<Option<Self>, String> {
        unsafe {
            let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
            let lib = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                return Ok(None);
            }
            let q = GetProcAddress(lib, c"nvapi_QueryInterface".as_ptr().cast()).ok_or("Driver NVIDIA thiếu NVAPI")?;
            let q: unsafe extern "C" fn(u32) -> *const c_void = std::mem::transmute(q);
            let find = |id: u32| { let p = q(id); if p.is_null() { Err(format!("Driver NVIDIA thiếu hàm {id:08X}")) } else { Ok(p) } };
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(find(0x0150_E828)?);
            let list: unsafe extern "C" fn(*mut Gpu, *mut u32) -> i32 = std::mem::transmute(find(0xE5AC_921F)?);
            let ids: unsafe extern "C" fn(Gpu, *mut u32, *mut u32, *mut u32, *mut u32) -> i32 = std::mem::transmute(find(0x2DDF_B66E)?);
            let write: Transfer = std::mem::transmute(find(0x283A_C65A)?);
            let read: Transfer = std::mem::transmute(find(0x4D7B_0709)?);
            if init() != 0 {
                return Err("NVAPI không khởi động được".into());
            }
            let (mut gpus, mut n) = ([null_mut(); 64], 0);
            if list(gpus.as_mut_ptr(), &mut n) != 0 {
                return Ok(None);
            }
            for &gpu in &gpus[..n.min(64) as usize] {
                let (mut dev, mut sub, mut rev, mut ext) = (0, 0, 0, 0);
                if ids(gpu, &mut dev, &mut sub, &mut rev, &mut ext) != 0 || sub & 0xFFFF != COLORFUL {
                    continue;
                }
                let g = Self { gpu, write, read };
                // App khác có thể chen vào giữa câu hỏi và câu trả lời.
                for _ in 0..3 {
                    if g.ask().is_some_and(|r| is_reply(&r)) {
                        return Ok(Some(g));
                    }
                    thread::sleep(Duration::from_millis(60));
                }
            }
            Ok(None)
        }
    }

    fn transfer(&self, f: Transfer, data: &mut [u8]) -> i32 {
        let mut i = I2c { version: size_of::<I2c>() as u32 | 3 << 16, display: 0, ddc: 0, address: ADDRESS << 1, register: null(), register_size: 0, data: data.as_mut_ptr(), size: data.len() as u32, speed: 0xFFFF, speed_khz: 0, port: 1, port_set: 1 };
        let mut unknown = 0;
        unsafe { f(self.gpu, &mut i, &mut unknown) }
    }

    /// Lệnh đọc thông tin chip, không đổi gì.
    fn ask(&self) -> Option<[u8; 64]> {
        self.query(&[0x81, 2])
    }

    fn query(&self, what: &[u8]) -> Option<[u8; 64]> {
        if self.transfer(self.write, &mut frame(what)) != 0 {
            return None;
        }
        // Chip cần chút thời gian soạn câu trả lời, nếu không sẽ đọc phải câu cũ.
        thread::sleep(Duration::from_millis(20));
        let mut r = [0u8; 64];
        (self.transfer(self.read, &mut r) == 0).then_some(r)
    }

    pub fn set(&self, z: &Zone, color: [u8; 3]) -> Result<(), String> {
        match self.transfer(self.write, &mut command(z, color)) {
            0 => Ok(()),
            e => Err(format!("NVAPI trả về {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        assert_eq!(size_of::<I2c>(), 0x40);
        // Hai khung có thật: câu hỏi và lệnh một màu của iGame.
        assert_eq!(frame(&[0x81, 2]), [0xAA, 0xEF, 0x81, 2, 0x1C, 2]);
        let z = Zone::default();
        let v = command(&z, [0, 255, 249]);
        assert_eq!(v[..9], [0xAA, 0xEF, 0x12, 3, 1, 255, 0, 255, 249]);
        assert_eq!((v.len(), u16::from_le_bytes([v[9], v[10]])), (11, 0xAA + 0xEF + 0x12 + 3 + 1 + 255 + 255 + 249));
        let len = |m: &str| command(&Zone { mode: m.into(), ..z.clone() }, [1; 3]).len();
        assert_eq!((len("off"), len("breathe"), len("cycle"), len("wave"), len("heat")), (7, 20, 15, 15, 11));
    }

    #[test]
    fn only_right_chip() {
        // Câu trả lời thật của card BattleAX RTX 5070 Ti.
        assert!(is_reply(&[0xAA, 0xEF, 0x81, 2, 1, 0x55, 0x72, 2, 0]));
        assert!(!is_reply(&[0xAA, 0xEF, 0x81, 2, 1, 0x55, 0x73, 2, 0]));
        assert!(!is_reply(&[0xFF; 8]) && !is_reply(&[0; 8]));
    }

    /// Theo dõi trạng thái đèn trên máy thật; chỉ gửi lệnh đọc.
    #[test]
    #[ignore]
    fn live_watch() {
        let g = GpuLight::open().unwrap().expect("chip không trả lời");
        let mut last = String::new();
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 8 {
            for q in [[0x91, 3], [0x92, 3]] {
                let now = format!("{q:02X?} {:02X?}", g.query(&q).map(|r| r[..22].to_vec()));
                if !last.contains(&now) {
                    println!("{:>5} ms {now}", t.elapsed().as_millis());
                    last += &now;
                }
            }
        }
    }

    /// Hỏi chip trên máy thật, không đổi màu.
    #[test]
    #[ignore]
    fn live_ask() {
        let t = std::time::Instant::now();
        let g = GpuLight::open().unwrap().expect("chip không trả lời");
        println!("mở {:?}", t.elapsed());
        for _ in 0..3 {
            let t = std::time::Instant::now();
            println!("{:02X?} {:?}", g.ask().map(|r| r[..24].to_vec()), t.elapsed());
        }
    }
}
