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
  nem-docker/    trait DockerApi, parser Engine API JSON, MockDocker
  nem-ssh/       kiểu dữ liệu SSH (russh sẽ vào ở bước spike)
  nem-storage/   ProfileStore (bộ nhớ trong; SQLite sau)
  nem-secrets/   SecretStore (bộ nhớ trong; OS keychain sau)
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

## Kiểm tra

```bash
cargo test --workspace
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
