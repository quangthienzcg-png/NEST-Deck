# Giao thức màn hình Jungle Leopard

Đọc từ app gốc 1.0.87 (`app.asar`, chủ yếu `main/_baseClass/device.js` và `serialport.js`), đã chạy thật với
`TXW818-ST7789S-2.8inch-ver`, firmware 3.1, 320×240.

- USB CDC, VID `33C3`, PID `7792` (hoặc `7788`), 2.000.000 baud, bật DTR và RTS.
- Mọi số nhiều byte là little-endian. "Tổng" là tổng các byte đứng trước, lấy 16 bit thấp.

## Lệnh

`55 AA | độ dài cả khung (2) | lệnh (1) | dữ liệu | tổng (2)`

| Lệnh | Ý nghĩa | App này |
|---|---|---|
| 6 | Hỏi thông tin; trả về khung cùng dạng, dữ liệu là JSON | dùng |
| 17 | Vào chế độ nhận ảnh trực tiếp, gửi lại mỗi 1,5 giây | dùng |
| 21 | Thời gian chờ khi mất tín hiệu, dữ liệu `00 03` | dùng |
| 33 | Đóng phiên (firmware từ 3.1) | dùng |
| 1, 3, 20, 37, 38 | Khởi động lại, đèn nền, chuyển động | không dùng |
| 12, 32, 35 | Nạp firmware, ghi vùng, ghi số serial | **cố ý không cài đặt**, có thể làm hỏng thiết bị |

## Ảnh trực tiếp

- Firmware trên 2.8: `độ dài JPEG (4) | JPEG | tổng (2)`
- Firmware 2.8 trở xuống: chỉ JPEG (theo mã gốc, chưa thử trên máy thật).
- JPEG baseline 4:2:0, đúng kích thước màn hình, tối đa 80 KB (50 KB với firmware cũ), tối đa 30 hình/giây.

## Trình tự

1. Gửi `FF D9 FF D9` rồi `00 00 00 00`, chờ 200 ms.
2. Lệnh 6, gom dữ liệu tới khi đọc được JSON.
3. Lệnh 21, lệnh 17, rồi gửi ảnh liên tục.
4. Khi thoát: `FF D9 FF D9`, lệnh 33.

Các mẫu có tên chứa `2.99`, `TXW813-ST7789-2.8inch` hoặc `qspi` nhận RGB565 thô, app này chưa hỗ trợ.

## Cảm biến

`SystemInfos.exe <tên> <giây> <0|1>` (cần admin) ghi `%TEMP%\<tên>.bin`: độ dài (4) + JSON UTF-8.

# Màn số DeepCool CH270 (HID 3633:0016)

Output report 64 byte, số nhiều byte theo big-endian:

| Byte | Nội dung |
|---|---|
| 0–5 | `10 68 01 06 23 01` |
| 6 | 0 tắt, 2 CPU, 4 GPU |
| 7–8, 9 | công suất CPU, đơn vị (1 là °F) |
| 10–13, 14, 15–16 | nhiệt độ CPU (f32), tải, xung MHz |
| 19–20, 21–24, 25, 26–27 | công suất, nhiệt độ (f32), tải, xung GPU |
| 40, 41 | tổng byte 1–39, `16` |

# Đèn GIGABYTE ITE 5711 (HID 048D:5711, usage FF89:00CC)

Feature report 64 byte, bắt đầu bằng `CC`. Vùng: 2 chipset, 4 RGB 12V, 5/6/7 ARGB 1/2/3, 9 nắp cổng sau.

| Byte | Nội dung |
|---|---|
| 1 | `20`+vùng, hoặc `90`+vùng−8 khi vùng từ 8 |
| 2–5 | 1 << vùng (LE) |
| 11, 12 | hiệu ứng (1 tĩnh, 2 thở, 4 đổi màu, 6 sóng), độ sáng |
| 14–16 | B, G, R |
| 22–27 | ba chu kỳ, ms (LE) |

Áp dụng: `CC 28 FF 07`. Không dùng `33`, `47`, `5E` vì chúng ghi vào bộ nhớ của chip.

# Đèn card Colorful (I2C 0x61, cổng 1, NVAPI I2CWriteEx/ReadEx)

Khung: `AA EF`, nội dung, tổng 16 bit LE của mọi byte trước đó.

| Nội dung | Ý nghĩa |
|---|---|
| `81 02` | hỏi chip; trả lời `AA EF 81 xx xx xx` + tổng |
| `12 03 00` | tắt |
| `12 03 01` sáng R G B | một màu |
| `12 03 02` R G B `00 FF 78 00 78 00` t1–t4 | thở |
| `12 03 03 00 00 68 01` sáng `01` tốc độ hướng | đổi màu dần |
