# NEM Docker Kit

Ứng dụng desktop (Windows 10/11, macOS 12+) quản lý Docker trên server qua SSH, không cần cài agent trên server.

- **Backend:** Rust, Tauri 2
- **Frontend:** React + TypeScript (Vite), i18n Việt/Anh
- **Thiết kế UI:** https://claude.ai/artifact/NXMSsAQerLDX1Nc6wTt1s9

> Trạng thái: khung dự án. Giao diện chạy với **dữ liệu mẫu**; tầng SSH và Docker thật sẽ có ở giai đoạn spike tiếp theo.

## Cấu trúc

```
crates/
  nem-core/      models dùng chung (server, container, compose), không IO
  nem-docker/    trait DockerApi, client HTTP Engine API (hyper), parser JSON, MockDocker
  nem-ssh/       phiên SSH (russh): xác thực agent/key/password, host key, exec, socket forward
  nem-remote/    ghép SSH + Docker: chọn transport (socket forward → dial-stdio), đo thời gian
  nem-storage/   SQLite: danh sách server, host key đã tin cậy (có migration)
  nem-secrets/   mật khẩu / passphrase trong Keychain (macOS) / Credential Manager (Windows)
apps/desktop/
  src/           React UI (components, i18n, api client)
  src-tauri/     app Tauri: state, commands
```

## Yêu cầu

- Rust stable (`rustup`)
- Node.js LTS + npm
- Windows: WebView2 (có sẵn trên Windows 10/11), Visual Studio Build Tools (C++)
- macOS: Xcode Command Line Tools

## Chạy

```bash
cd apps/desktop
npm install
npm run tauri dev      # mở app desktop
```

Chỉ làm UI trong trình duyệt (dùng dữ liệu mẫu phía TypeScript):

```bash
cd apps/desktop
npm run dev            # http://localhost:1420
```

## Server test (Docker-in-Docker + SSH)

Cần Docker Desktop. Server test chỉ nghe trên `127.0.0.1:2222`, user `deploy`,
đăng nhập bằng key sinh ra trong `dev/test-server/keys/` (đã gitignore).

```bash
./dev/test-server/up.sh                       # dựng + tạo container mẫu (shop-api, backup-nightly)
NETEM_DELAY=50ms ./dev/test-server/up.sh      # giả lập server ở xa (~100 ms RTT)
ALLOW_FORWARDING=no ./dev/test-server/up.sh   # chặn socket forward để thử dial-stdio
docker compose -f dev/test-server/compose.yml down -v   # xoá
```

Khi key đã có, bản debug của app tự thêm server **test-server** (nhóm Dev).
Bấm **Kết nối** để vào server thật.

## Dữ liệu của app

- Danh sách server và host key đã tin cậy: file SQLite `nem-docker-kit.db` trong
  thư mục dữ liệu của app (macOS: `~/Library/Application Support/lab.nem.dockerkit/`,
  Windows: `%APPDATA%\lab.nem.dockerkit\`).
- Mật khẩu và passphrase chỉ nằm trong Keychain của hệ điều hành (service
  `lab.nem.dockerkit`). Bỏ chọn "Lưu trong Keychain" thì chỉ giữ trong bộ nhớ đến khi tắt app.
- Server lưu bằng form phải có host key đã được tin cậy; key lạ hoặc bị đổi sẽ bị từ chối
  trước khi gửi thông tin đăng nhập.
- Bản debug: `NEM_DEMO=1 npm run tauri dev` để thêm các server mẫu (dữ liệu giả).

Đo hiệu năng kết nối:

```bash
cargo run --release -p nem-remote --example spike -- \
  --host 127.0.0.1 --port 2222 --user deploy \
  --key dev/test-server/keys/id_ed25519 --n 30
```

## Kiểm tra

```bash
cargo test --workspace
cargo test -p nem-desktop -- --ignored   # cần server test đang chạy
cargo clippy --workspace --all-targets
cd apps/desktop && npm run build
```

## Đóng gói

```bash
cd apps/desktop
npm run tauri build    # .dmg/.app trên macOS, .msi/.exe trên Windows
```

Icon được sinh từ `apps/desktop/app-icon.png` (tạo bởi `node scripts/make-icon.mjs`) bằng `npm run tauri icon app-icon.png`.

## Thêm ngôn ngữ / chuỗi mới

Sửa `apps/desktop/src/i18n/locales/vi.json` và `en.json` (giữ cùng bộ khoá).
