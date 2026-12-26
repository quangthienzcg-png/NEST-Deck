# NEST-Deck

App Windows gom việc điều khiển màn hình nhỏ, đèn, card đồ hoạ và quạt vỏ vào một chỗ, viết bằng Rust và Tauri 2.

![Trang Tổng quan](docs/anh/tong-quan.png)

> [!WARNING]
> App điều khiển phần cứng thật và mới chạy thử trên **một máy** (bảng dưới). Các kênh quạt gắn với đúng bo mạch đó.
> Máy khác bo mạch thì đừng bật phần quạt khi chưa tự kiểm tra lại trong `src/cpu.rs`. Bạn tự chịu rủi ro khi dùng.

## Làm được gì

- **Màn hình 2.8" Jungle Leopard**: kéo thả số liệu, vòng đo, biểu đồ, chữ, giờ trên nền màu, ảnh hoặc video.
- **Tự động**: đổi theme khi chơi game hoặc rời máy, giảm sáng ban đêm, báo khi máy nóng.
- **Đèn**: bo mạch, quạt và card, chỉnh chung hoặc từng nơi.
- **Màn số trên vỏ DeepCool CH270**: hiện CPU, GPU hoặc luân phiên.
- **Card NVIDIA**: ba mức có sẵn và mức tự chỉnh. Tăng xung phải bấm giữ trong 20 giây, không thì tự về mức cũ.
- **Quạt vỏ**: chạy theo nhiệt độ. Quạt CPU luôn do bo mạch tự lo.

| Sửa theme | Card và quạt |
|---|---|
| ![Sửa theme](docs/anh/man-hinh.png) | ![Card và quạt](docs/anh/card-va-quat.png) |

## Phần cứng đã chạy thử

| Phần | Thiết bị |
|---|---|
| Màn hình | Jungle Leopard 2.8" 320×240, USB `33C3:7792`, firmware 3.1 |
| Vỏ | DeepCool CH270, USB `3633:0016` |
| Bo mạch | GIGABYTE B860M AORUS ELITE WIFI6E (đèn ITE 5711, quạt IT8696E) |
| Card | Colorful BattleAX RTX 5070 Ti |
| CPU | Intel Core Ultra 7 265KF |
| Hệ điều hành | Windows 11 |

Thiếu thiết bị nào thì phần đó báo không thấy, các phần khác vẫn chạy.

## Build

Cần [Rust](https://rustup.rs) bản MSVC và WebView2 (Windows 11 có sẵn).

```powershell
cargo test --release
cargo build --release
```

File chạy nằm ở `target\release\nest-deck.exe`. Giao diện nằm sẵn trong file này, nên sửa `ui/` xong phải build lại.
Theme và cài đặt được lưu trong thư mục `data` cạnh file chạy.

## Cài đặt

Hai file dưới đây không nằm trong repo. Tải về và đặt trong thư mục `Kem theo` cạnh file chạy:

- **PawnIO_setup.exe** từ [pawnio.eu](https://pawnio.eu): driver để đọc nhiệt độ CPU và chỉnh quạt. Cài trước.
- **ffmpeg.exe** từ [ffmpeg.org](https://ffmpeg.org/download.html): chỉ cần khi nhập video. Có sẵn trong `PATH` cũng được.

Sau đó mở app, vào **Cài đặt** và bật **Dịch vụ phần cứng**. Windows hỏi quyền quản trị một lần.

Không chạy cùng lúc với Jungle Leopard, DeepCool, GIGABYTE Control Center và iGame Center, vì chúng giành cùng thiết bị.

## Luật an toàn

Dịch vụ `LeopardSensors` chạy quyền SYSTEM từ `C:\Program Files\Leopard Display Sensors`, để file của nó chỉ quản trị viên thay được.
App chỉ gửi cho dịch vụ các con số mong muốn; dịch vụ tự kẹp giới hạn và không chạy lệnh nào từ app.

- App ngừng gửi nhịp 10 giây: card về mặc định, quạt về giá trị gốc của bo mạch.
- Máy tắt ngang hoặc driver đặt lại xung khi đang ép: mức đó bị bỏ, không tự áp lại.
- Quạt vỏ thấp nhất 40%, từ 90°C chạy 100%. Quạt đứng, mất nhiệt độ hoặc bị app khác ghi đè thì trả cho bo mạch.
- Công suất theo khoảng card cho phép, xung nhân ±300 MHz, xung bộ nhớ −1000 đến +2000 MHz.
- Không đụng quạt CPU, điện áp, xung CPU, BIOS hay firmware.

Phần lớn các luật này có test trong `src/tune.rs`.

## Mã nguồn

| File | Việc |
|---|---|
| `main.rs` | Cửa sổ, khay hệ thống, lệnh cho giao diện |
| `engine.rs`, `protocol.rs` | Các luồng chạy, giao thức màn hình |
| `render.rs`, `media.rs`, `model.rs` | Vẽ hình, nhập ảnh và video, dữ liệu theme |
| `sensors.rs`, `director.rs` | Số liệu máy, tự đổi theme |
| `rig.rs`, `gpu_light.rs` | Màn số trên vỏ, đèn |
| `cpu.rs`, `tune.rs` | Dịch vụ phần cứng, card và quạt, luật an toàn |
| `ui/` | Giao diện, HTML, CSS và JavaScript thuần |

Giao thức các thiết bị: [docs/GIAO-THUC.md](docs/GIAO-THUC.md).

Tên cũ của dự án là Leopard Display. Tên dịch vụ và mã định danh `local.leopard.display` được giữ để bản đã cài vẫn chạy.

## Thành phần của người khác

- `assets/pawnio`: module của PawnIO, giấy phép LGPL 2.1 ([COPYING](assets/pawnio/COPYING)).
- `ui/fonts`: Neue Kaine của Oszkár Sztanyó, Việt hoá bởi Dafont.VN ([giấy phép](ui/fonts/license.txt)).

Dự án độc lập, không thuộc và không được bảo trợ bởi Jungle Leopard, DeepCool, GIGABYTE, Colorful hay NVIDIA.
