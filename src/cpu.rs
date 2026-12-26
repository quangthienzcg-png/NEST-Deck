//! Dịch vụ phần cứng. Đọc thanh ghi CPU, chỉnh quạt và card cần quyền admin, nên
//! chúng nằm trong một dịch vụ Windows ở Program Files. App xem số qua một vùng
//! nhớ chỉ đọc và gửi mong muốn (`tune::Order`, toàn số nguyên) qua vùng thứ hai;
//! dịch vụ tự kẹp giới hạn, không chạy lệnh nào từ app.

use crate::tune::{fan_state, gpu_state, Chip, Fans, Level, Nvidia, Order, Tuner};
use std::{ffi::{c_void, CStr, OsString}, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr::null_mut, sync::{mpsc, Arc, Mutex}, thread, time::{Duration, Instant}};
use windows_service::{define_windows_service, service::*, service_control_handler::{self, ServiceControlHandlerResult}, service_dispatcher, service_manager::{ServiceManager, ServiceManagerAccess}};
use windows_sys::Win32::{Foundation::{CloseHandle, FreeLibrary, LocalFree, HANDLE, HMODULE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0}, Security::{Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES}, System::{LibraryLoader::{GetProcAddress, LoadLibraryW}, Memory::*, Threading::{CreateMutexW, ReleaseMutex, GetCurrentThread, SetThreadAffinityMask, WaitForSingleObject, GetExitCodeProcess, INFINITE}}, UI::{Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW}, WindowsAndMessaging::SW_HIDE}};

// Tên kỹ thuật giữ từ thời app còn tên Leopard Display, để dịch vụ đã cài vẫn dùng được.
const SERVICE: &str = "LeopardSensors";
const MAPPING: &str = "Global\\LeopardSensors";
const ORDERS: &str = "Global\\LeopardOrders";
const MAGIC: u32 = 0x4C50_5332;
const PAWN: &str = r"C:\Program Files\PawnIO\PawnIOLib.dll";
static MSR: &[u8] = include_bytes!("../assets/pawnio/IntelMSR.bin");
static LPC: &[u8] = include_bytes!("../assets/pawnio/LpcIO.bin");

type Any<T> = Result<T, Box<dyn std::error::Error>>;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cpu {
    magic: u32,
    seq: u32,
    pub temp: f32,
    pub power: f32,
    pub clock: f32,
    pub rpm: [u32; 6],
    pub fan_state: u32,
    pub fan_percent: u32,
    pub gpu_state: u32,
    pub gpu_id: u32,
    pub trial: u32,
    pub gpu: Level,
    /// (thấp nhất, cao nhất, mặc định) W
    pub power_range: [u32; 3],
}

impl Cpu {
    pub fn seq(&self) -> u32 {
        self.seq
    }
}

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/* ---- phía app ---- */

pub struct Client {
    view: *mut c_void,
    map: HANDLE,
    seq: u32,
    changed: Option<Instant>,
}
// Con trỏ chỉ dùng trong luồng cảm biến.
unsafe impl Send for Client {}
impl Client {
    pub fn new() -> Self {
        Self { view: null_mut(), map: null_mut(), seq: 0, changed: None }
    }
    /// `None` khi dịch vụ không chạy hoặc đã ngừng cập nhật.
    pub fn read(&mut self) -> Option<Cpu> {
        unsafe {
            if self.view.is_null() {
                self.map = OpenFileMappingW(FILE_MAP_READ, 0, wide(MAPPING).as_ptr());
                if self.map.is_null() {
                    return None;
                }
                self.view = MapViewOfFile(self.map, FILE_MAP_READ, 0, 0, size_of::<Cpu>()).Value;
                if self.view.is_null() {
                    self.close();
                    return None;
                }
            }
            let c = std::ptr::read_volatile(self.view as *const Cpu);
            if c.magic == MAGIC && c.seq != self.seq {
                self.changed = (self.seq != 0).then(Instant::now);
                self.seq = c.seq;
            }
            if self.changed.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
                return Some(c);
            }
            // Dịch vụ có thể đã khởi động lại với vùng nhớ mới.
            if self.changed.is_some() || c.magic != MAGIC {
                self.close();
            }
            None
        }
    }
    fn close(&mut self) {
        unsafe {
            if !self.view.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view });
            }
            if !self.map.is_null() {
                CloseHandle(self.map);
            }
        }
        // Gán từng trường: gán cả *self sẽ gọi Drop, mà Drop gọi lại hàm này.
        (self.view, self.map, self.seq, self.changed) = (null_mut(), null_mut(), 0, None);
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.close();
    }
}

/// Đầu gửi mong muốn cho dịch vụ.
pub struct Orders {
    view: *mut c_void,
    map: HANDLE,
    beat: u32,
}
unsafe impl Send for Orders {}
impl Orders {
    pub fn new() -> Self {
        Self { view: null_mut(), map: null_mut(), beat: 0 }
    }
    /// Gọi mỗi giây; ngừng gọi thì dịch vụ trả mọi thứ về mặc định.
    pub fn send(&mut self, o: Order, online: bool) {
        unsafe {
            if !online {
                return self.close();
            }
            if self.view.is_null() {
                self.map = OpenFileMappingW(FILE_MAP_WRITE, 0, wide(ORDERS).as_ptr());
                if self.map.is_null() {
                    return;
                }
                self.view = MapViewOfFile(self.map, FILE_MAP_WRITE, 0, 0, size_of::<Order>()).Value;
                if self.view.is_null() {
                    return self.close();
                }
            }
            self.beat = self.beat.wrapping_add(1);
            std::ptr::write_volatile(self.view as *mut Order, Order { beat: self.beat, ..o }.sealed());
        }
    }
    fn close(&mut self) {
        unsafe {
            if !self.view.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view });
            }
            if !self.map.is_null() {
                CloseHandle(self.map);
            }
        }
        (self.view, self.map) = (null_mut(), null_mut());
    }
}
impl Drop for Orders {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn installed() -> bool {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|m| m.open_service(SERVICE, ServiceAccess::QUERY_STATUS)).is_ok()
}

/// Cài hoặc gỡ dịch vụ; Windows hỏi quyền admin. Chờ tới khi xong.
pub fn setup(on: bool) -> Result<(), String> {
    if on && !Path::new(PAWN).exists() {
        return Err("Chưa có driver PawnIO. Mở PawnIO_setup.exe trong thư mục \"Kem theo\" cạnh app để cài, rồi bật lại.".into());
    }
    elevate(if on { "--sensor-install" } else { "--sensor-remove" }, "Không cài được dịch vụ phần cứng.")
}

/// Chạy lại chính app này với quyền quản trị cho một việc rồi chờ xong.
pub fn elevate(arg: &str, failed: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (verb, file, args) = (wide("runas"), wide(exe), wide(arg));
    let mut i: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    i.fMask = SEE_MASK_NOCLOSEPROCESS;
    i.lpVerb = verb.as_ptr();
    i.lpFile = file.as_ptr();
    i.lpParameters = args.as_ptr();
    i.nShow = SW_HIDE;
    let mut code = 1;
    unsafe {
        if ShellExecuteExW(&mut i) == 0 || i.hProcess.is_null() {
            return Err("Windows chưa cấp quyền quản trị nên chưa đổi được.".into());
        }
        WaitForSingleObject(i.hProcess, INFINITE);
        GetExitCodeProcess(i.hProcess, &mut code);
        CloseHandle(i.hProcess);
    }
    if code == 0 { Ok(()) } else { Err(failed.into()) }
}

/* ---- phía admin ---- */

fn home() -> PathBuf {
    PathBuf::from(r"C:\Program Files\Leopard Display Sensors")
}

pub fn install() -> Any<()> {
    remove()?;
    // Chạy từ Program Files để không ai ngoài admin thay được file của dịch vụ.
    std::fs::create_dir_all(home())?;
    let exe = home().join("leopard-sensors.exe");
    std::fs::copy(std::env::current_exe()?, &exe)?;
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let s = m.create_service(&ServiceInfo {
        name: SERVICE.into(),
        display_name: "NEST-Deck Sensors".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec!["--sensor-service".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    }, ServiceAccess::START | ServiceAccess::CHANGE_CONFIG)?;
    // Chết ngang thì chạy lại sau một giây để trả quạt và card về mặc định.
    s.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
        reboot_msg: None,
        command: None,
        // Lần cuối được lặp mãi, nên để thưa.
        actions: Some([1, 5, 60].map(|s| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(s) }).to_vec()),
    })?;
    s.set_failure_actions_on_non_crash_failures(true)?;
    let _ = s.set_description("Đọc nhiệt độ CPU, chỉnh quạt vỏ và card đồ hoạ cho NEST-Deck. Tự trả về mặc định khi app tắt.");
    s.start::<OsString>(&[])?;
    Ok(())
}

pub fn remove() -> Any<()> {
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    if let Ok(s) = m.open_service(SERVICE, ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS) {
        let _ = s.stop();
        for _ in 0..50 {
            if s.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        s.delete()?;
        drop(s);
        std::thread::sleep(Duration::from_millis(300));
    }
    // Chỉ xoá đúng file app này đã đặt vào.
    let _ = std::fs::remove_file(home().join("leopard-sensors.exe"));
    let _ = std::fs::remove_dir(home());
    Ok(())
}

type Open = unsafe extern "system" fn(*mut HANDLE) -> i32;
type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> i32;
type Exec = unsafe extern "system" fn(HANDLE, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> i32;
type Close = unsafe extern "system" fn(HANDLE) -> i32;

struct Pawn {
    lib: HMODULE,
    h: HANDLE,
    exec: Exec,
    close: Close,
}
impl Pawn {
    fn open(module: &[u8]) -> Any<Self> {
        unsafe {
            let lib = LoadLibraryW(wide(PAWN).as_ptr());
            if lib.is_null() {
                return Err("không nạp được PawnIOLib".into());
            }
            let f = |n: &[u8]| GetProcAddress(lib, n.as_ptr()).ok_or("PawnIOLib thiếu hàm");
            let open: Open = std::mem::transmute(f(b"pawnio_open\0")?);
            let load: Load = std::mem::transmute(f(b"pawnio_load\0")?);
            let exec: Exec = std::mem::transmute(f(b"pawnio_execute\0")?);
            let close: Close = std::mem::transmute(f(b"pawnio_close\0")?);
            let mut h = null_mut();
            let r = open(&mut h);
            if r < 0 {
                return Err(format!("pawnio_open {r:X}").into());
            }
            let m = Self { lib, h, exec, close };
            let r = load(h, module.as_ptr(), module.len());
            if r < 0 { Err(format!("pawnio_load {r:X}").into()) } else { Ok(m) }
        }
    }
    fn call<const N: usize>(&self, name: &CStr, input: &[u64]) -> Option<[u64; N]> {
        let (mut out, mut n) = ([0u64; N], 0usize);
        let r = unsafe { (self.exec)(self.h, name.as_ptr().cast(), input.as_ptr(), input.len(), out.as_mut_ptr(), N, &mut n) };
        (r >= 0 && n == N).then_some(out)
    }
    fn msr(&self, msr: u64) -> Option<u64> {
        self.call::<1>(c"ioctl_read_msr", &[msr]).map(|v| v[0])
    }
}
impl Drop for Pawn {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.h);
            FreeLibrary(self.lib);
        }
    }
}

/// Chip quạt ITE IT8696E trên bo B860M AORUS ELITE.
struct Ite {
    p: Pawn,
    lock: HANDLE,
    base: u64,
}
impl Ite {
    fn open() -> Any<Self> {
        let p = Pawn::open(LPC)?;
        // Khoá chung mà các phần mềm đọc cảm biến đều dùng.
        let lock = unsafe { CreateMutexW(null_mut(), 0, wide(r"Global\Access_ISABUS.HTP.Method").as_ptr()) };
        if lock.is_null() {
            return Err("không mở được khoá bus".into());
        }
        let mut i = Self { p, lock, base: 0 };
        let found = i.locked(|p, _| {
            p.call::<0>(c"ioctl_select_slot", &[0])?;
            for b in [0x87, 0x01, 0x55, 0x55] {
                p.call::<0>(c"ioctl_pio_outb", &[0x2E, b])?;
            }
            let id = p.call::<1>(c"ioctl_superio_inw", &[0x20])?[0];
            let base = if id == 0x8696 {
                p.call::<0>(c"ioctl_find_bars", &[])?;
                p.call::<0>(c"ioctl_superio_outb", &[7, 4])?;
                p.call::<1>(c"ioctl_superio_inw", &[0x60])?[0]
            } else { 0 };
            p.call::<0>(c"ioctl_superio_outb", &[2, 2])?;
            Some(base)
        });
        i.base = found.filter(|b| *b >= 0x100).ok_or("không phải chip quạt đã biết")?;
        Ok(i)
    }
    fn locked<T>(&self, f: impl FnOnce(&Pawn, u64) -> Option<T>) -> Option<T> {
        unsafe {
            let r = WaitForSingleObject(self.lock, 500);
            if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
                return None;
            }
            let v = f(&self.p, self.base);
            ReleaseMutex(self.lock);
            v
        }
    }
}
impl Chip for Ite {
    fn get(&mut self, reg: u8) -> Option<u8> {
        self.locked(|p, b| {
            p.call::<0>(c"ioctl_pio_outb", &[b + 5, reg as u64])?;
            p.call::<1>(c"ioctl_pio_inb", &[b + 6]).map(|v| v[0] as u8)
        })
    }
    fn put(&mut self, reg: u8, v: u8) -> bool {
        self.locked(|p, b| {
            p.call::<0>(c"ioctl_pio_outb", &[b + 5, reg as u64])?;
            p.call::<0>(c"ioctl_pio_outb", &[b + 6, v as u64])
        }).is_some()
    }
}
impl Drop for Ite {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.lock) };
    }
}

fn temp(tjmax: u64, status: u64) -> f32 {
    ((tjmax >> 16) & 0xFF) as f32 - ((status >> 16) & 0x7F) as f32
}
fn watts(unit: u64, before: u32, after: u32, secs: f32) -> f32 {
    after.wrapping_sub(before) as f32 * 0.5f32.powi(((unit >> 8) & 0x1F) as i32) / secs
}

/// Vùng nhớ chung do dịch vụ tạo, quyền theo SDDL.
fn share<T>(name: &str, sddl: &str) -> Any<*mut T> {
    unsafe {
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), 1, &mut sd, null_mut()) == 0 {
            return Err("SDDL".into());
        }
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        // Giữ tới khi tiến trình kết thúc.
        let map = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, size_of::<T>() as u32, wide(name).as_ptr());
        LocalFree(sd);
        if map.is_null() {
            return Err("CreateFileMapping".into());
        }
        let view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, size_of::<T>()).Value as *mut T;
        if view.is_null() { Err("MapViewOfFile".into()) } else { Ok(view) }
    }
}

/// Trao đổi giữa vòng chính và luồng card.
#[derive(Default)]
struct Desk {
    order: Option<Order>,
    state: u32,
    id: u32,
    trial: u32,
    level: Level,
    range: [u32; 3],
    temp: Option<(Instant, f32)>,
}

/// Luồng riêng: driver card treo thì vòng quạt vẫn chạy.
fn gpu_loop(desk: &Mutex<Desk>, stop: mpsc::Receiver<()>) {
    let lock = || desk.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(nvml) = nvml_wrapper::Nvml::init() else { return };
    let Ok(dev) = nvml.device_by_index(0) else { return };
    let mut t = Tuner::new(Nvidia(dev), home().join("oc.on"), Instant::now());
    while let Err(mpsc::RecvTimeoutError::Timeout) = stop.recv_timeout(Duration::from_millis(500)) {
        let order = lock().order;
        let now = Instant::now();
        t.step(order.as_ref(), now);
        let temp = crate::tune::Card::temp(&t.card).map(|v| (now, v as f32));
        let p = crate::tune::Card::power(&t.card);
        let mut d = lock();
        (d.state, d.id, d.trial, d.level, d.range, d.temp) = (t.state, t.id, t.trial_left(now), t.level(), [p.0, p.1, p.2], temp);
    }
    t.close();
}

fn serve(stop: mpsc::Receiver<()>) -> Any<()> {
    // Trước hết trả quạt và card về mặc định nếu lần trước chết ngang; mọi thứ
    // có thể hỏng khác đều phải đứng sau hai việc này.
    let mut fans = Ite::open().ok().map(|c| Fans::new(c, home().join("fans.txt"), Instant::now()));
    let desk = Arc::new(Mutex::new(Desk::default()));
    let (gpu_stop, gpu_rx) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let d = desk.clone();
    thread::spawn(move || {
        gpu_loop(&d, gpu_rx);
        let _ = done.send(());
    });

    let result = exchange(stop, &mut fans, &desk);
    if let Some(f) = &mut fans {
        for _ in 0..5 {
            f.release();
        }
    }
    let _ = gpu_stop.send(());
    let _ = finished.recv_timeout(Duration::from_secs(5));
    result
}

/// Đọc cảm biến, nhận mong muốn, lái quạt, cho tới khi được bảo dừng.
fn exchange(stop: mpsc::Receiver<()>, fans: &mut Option<Fans<Ite>>, desk: &Mutex<Desk>) -> Any<()> {
    let msr = Pawn::open(MSR)?;
    // Nhân 0 là nhân hiệu năng: xung của nó đại diện cho CPU.
    unsafe { SetThreadAffinityMask(GetCurrentThread(), 1) };
    let view: *mut Cpu = share(MAPPING, "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;AU)")?;
    let orders: *mut Order = share(ORDERS, "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)")?;
    let (tj, unit) = (msr.msr(0x1A2).ok_or("0x1A2")?, msr.msr(0x606).ok_or("0x606")?);
    let mut last = (msr.msr(0x611).unwrap_or(0) as u32, Instant::now());
    let mut c = Cpu { magic: MAGIC, ..Default::default() };
    let (mut order, mut heard) = (Order::default(), None::<Instant>);
    let mut warm: Option<f32> = None;
    while let Err(mpsc::RecvTimeoutError::Timeout) = stop.recv_timeout(Duration::from_secs(1)) {
        let now = Instant::now();
        let read = (msr.msr(0x1B1), msr.msr(0x611), msr.msr(0x198));
        let mut cpu = None;
        if let (Some(st), Some(e), Some(ps)) = read {
            let w = watts(unit, last.0, e as u32, last.1.elapsed().as_secs_f32());
            last = (e as u32, now);
            c.temp = temp(tj, st);
            cpu = Some(c.temp);
            // Bộ đếm về 0 sau khi máy ngủ dậy: bỏ mẫu vô lý đó.
            if w < 1000.0 {
                c.power = w;
            }
            c.clock = ((ps >> 8) & 0xFF) as f32 * 100.0;
        }

        let o = unsafe { std::ptr::read_volatile(orders) };
        if o.valid() && o.beat != order.beat {
            order = o;
            heard = Some(now);
        }
        let live = heard.is_some_and(|t| now - t < Duration::from_secs(10)).then_some(order);
        let gpu_temp = {
            let mut d = desk.lock().unwrap_or_else(|e| e.into_inner());
            d.order = live;
            (c.gpu_state, c.gpu_id, c.trial, c.gpu, c.power_range) = (d.state, d.id, d.trial, d.level, d.range);
            d.temp.filter(|(t, _)| now - *t < Duration::from_secs(5)).map(|(_, v)| v)
        };
        if c.power_range[1] == 0 {
            c.gpu_state = gpu_state::NONE;
        }
        // Nhiệt độ CPU nhảy theo từng tác vụ ngắn nên lấy trung bình trượt.
        warm = cpu.map(|t| t.max(gpu_temp.unwrap_or(0.0))).map(|t| warm.map_or(t, |w| w + (t - w) * 0.2));
        match fans {
            Some(f) => {
                f.step(live.as_ref(), warm, now);
                (c.rpm, c.fan_state, c.fan_percent) = (f.rpm, f.state, f.percent);
            }
            None => c.fan_state = fan_state::NONE,
        }
        c.seq = c.seq.wrapping_add(1).max(1);
        unsafe { std::ptr::write_volatile(view, c) };
    }
    Ok(())
}

define_windows_service!(ffi_main, service_main);

pub fn run_service() {
    let _ = service_dispatcher::start(SERVICE, ffi_main);
}

fn service_main(_: Vec<OsString>) {
    let (tx, rx) = mpsc::channel();
    let Ok(h) = service_control_handler::register(SERVICE, move |ev| match ev {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else { return };
    let set = |state, code| {
        let _ = h.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::ZERO,
            process_id: None,
        });
    };
    set(ServiceState::Running, 0);
    let r = serve(rx);
    set(ServiceState::Stopped, r.is_err() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Chạy vòng dịch vụ thật khi chưa cài, cần quyền quản trị, tối đa bốn phút. Tham số cuối
    /// `--skip=<file>` là nơi ghi kết quả. Ghi "stop" vào `<file>.cmd` để dừng gọn, "crash" để
    /// chết ngang; chết ngang thì được chạy lại như Windows làm với dịch vụ thật.
    #[test]
    #[ignore]
    fn live_as_admin() {
        std::fs::create_dir_all(home()).unwrap();
        let arg = std::env::args().last().unwrap();
        let out = arg.trim_start_matches("--skip=").to_string();
        let note = |s: String| {
            use std::io::Write;
            let _ = writeln!(std::fs::OpenOptions::new().create(true).append(true).open(&out).unwrap(), "{s}");
        };
        if std::env::var("LEOPARD_INNER").is_err() {
            for _ in 0..3 {
                let s = std::process::Command::new(std::env::current_exe().unwrap()).args(std::env::args().skip(1)).env("LEOPARD_INNER", "1").status().unwrap();
                note(format!("tiến trình con: {s}"));
                if s.code() != Some(9) {
                    break;
                }
            }
            return;
        }
        let cmd = format!("{out}.cmd");
        let _ = std::fs::remove_file(&cmd);
        let (tx, rx) = mpsc::channel();
        let t = std::thread::spawn(move || serve(rx).map_err(|e| e.to_string()));
        let end = Instant::now() + Duration::from_secs(240);
        while Instant::now() < end && !t.is_finished() {
            match std::fs::read_to_string(&cmd).unwrap_or_default().trim() {
                "stop" => break,
                "crash" => {
                    let _ = std::fs::remove_file(&cmd);
                    std::process::exit(9);
                }
                _ => std::thread::sleep(Duration::from_millis(200)),
            }
        }
        let _ = tx.send(());
        note(format!("{:?}", t.join()));
    }

    #[test]
    fn client_survives_missing_service() {
        let mut c = Client::new();
        c.close();
        c.close();
        drop(c);
    }

    #[test]
    fn decodes_registers() {
        assert_eq!(temp(105 << 16, 56 << 16 | 0x8000_0000), 49.0);
        // 2^-14 J mỗi đơn vị; bộ đếm 32 bit có thể tràn.
        assert_eq!(watts(14 << 8, 0, 16384 * 50, 1.0), 50.0);
        assert_eq!(watts(14 << 8, u32::MAX - 16383, 16384 * 9, 1.0), 10.0);
    }
}
