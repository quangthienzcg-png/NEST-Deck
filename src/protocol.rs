//! Giao thức nối tiếp của màn hình (VID 33C3). Xem docs/GIAO-THUC.md.
//!
//! Chỉ có các lệnh an toàn. Lệnh nạp firmware (12), ghi vùng (32) và ghi số
//! serial (35) của app gốc cố ý không được cài đặt.

use serde::Deserialize;

pub const VID: u16 = 0x33C3;
pub const PIDS: [u16; 2] = [0x7792, 0x7788];
pub const BAUD: u32 = 2_000_000;

pub const CMD_INFO: u8 = 6;
pub const CMD_LIVE: u8 = 17;
pub const CMD_IDLE_TIMEOUT: u8 = 21;
pub const CMD_CLOSE: u8 = 33;

/// Hai dấu kết thúc JPEG liên tiếp: buộc thiết bị thoát trạng thái nhận ảnh dở.
pub const FLUSH: [u8; 4] = [0xFF, 0xD9, 0xFF, 0xD9];

fn sum16(b: &[u8]) -> [u8; 2] {
    (b.iter().fold(0u32, |a, &x| a.wrapping_add(x as u32)) as u16).to_le_bytes()
}

/// `55 AA | độ dài cả khung (LE16) | lệnh | dữ liệu | tổng byte (LE16)`
pub fn command(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0x55, 0xAA];
    v.extend(((payload.len() + 7) as u16).to_le_bytes());
    v.push(cmd);
    v.extend(payload);
    let s = sum16(&v);
    v.extend(s);
    v
}

/// Khung ảnh trực tiếp. Firmware mới hơn 2.8 cần độ dài (LE32) và tổng byte.
pub fn frame(jpeg: &[u8], version: f32) -> Vec<u8> {
    if version <= 2.8 {
        return jpeg.to_vec();
    }
    let mut v = Vec::with_capacity(jpeg.len() + 6);
    v.extend((jpeg.len() as u32).to_le_bytes());
    v.extend(jpeg);
    let s = sum16(&v);
    v.extend(s);
    v
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInfo {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub version: String,
}

impl DeviceInfo {
    pub fn version_num(&self) -> f32 {
        let s: String = self.version.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
        s.parse().unwrap_or(3.1)
    }
    /// Các mẫu này nhận RGB565 thô thay vì JPEG, chưa hỗ trợ.
    pub fn is_raw_rgb(&self) -> bool {
        ["2.99", "TXW813-ST7789-2.8inch", "qspi"].iter().any(|m| self.model.contains(m))
    }
    /// Giới hạn KB mỗi ảnh mà app gốc áp dụng.
    pub fn max_jpeg(&self) -> usize {
        1024 * if self.version_num() > 2.8 { 80 } else { 50 }
    }
}

/// Tìm JSON trong dữ liệu trả lời của lệnh 6; `None` khi chưa nhận đủ.
pub fn parse_info(buf: &[u8]) -> Option<DeviceInfo> {
    #[derive(Deserialize)]
    struct Reply {
        data: DeviceInfo,
    }
    let start = buf.iter().position(|&b| b == b'{')?;
    let end = buf.iter().rposition(|&b| b == b'}')?;
    let info = serde_json::from_slice::<Reply>(buf.get(start..=end)?).ok()?.data;
    let ok = |v| (16..=4096).contains(&v);
    (ok(info.width) && ok(info.height)).then_some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_layout() {
        assert_eq!(command(CMD_INFO, &[]), [0x55, 0xAA, 7, 0, 6, 0x0C, 0x01]);
        assert_eq!(command(CMD_IDLE_TIMEOUT, &[0, 3]), [0x55, 0xAA, 9, 0, 21, 0, 3, 0x20, 0x01]);
    }

    #[test]
    fn frame_layout() {
        assert_eq!(frame(&[0xFF, 0xD8], 3.1), [2, 0, 0, 0, 0xFF, 0xD8, 0xD9, 0x01]);
        assert_eq!(frame(&[0xFF, 0xD8], 2.8), [0xFF, 0xD8]);
    }

    #[test]
    fn info_reply_from_real_log() {
        let json = br#"{"cmd":"info","data":{"uid":"41D7","width":320,"height":240,"diplay_on":true,"brightness":80,"model":"TXW818-ST7789S-2.8inch-ver","version":"3.1","angle":0}}"#;
        let msg = command(CMD_INFO, json);
        assert!(parse_info(&msg[..60]).is_none());
        let i = parse_info(&msg).unwrap();
        assert_eq!((i.width, i.height, i.version_num()), (320, 240, 3.1));
        assert!(!i.is_raw_rgb());
        assert_eq!(i.max_jpeg(), 80 * 1024);
    }
}
