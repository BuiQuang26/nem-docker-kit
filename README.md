<div align="center">

<img src="apps/desktop/app-icon.png" alt="NEM Docker Kit logo" width="88" height="88" />

# NEM Docker Kit

**A lightweight, agentless desktop client for managing Docker on remote servers over SSH.**

[![Tauri 2](https://img.shields.io/badge/Tauri-2.x-24C8DB?logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust 1.92+](https://img.shields.io/badge/Rust-1.92%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React 19](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=11141A)](https://react.dev/)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue)](#license)
[![Platform](https://img.shields.io/badge/Platform-macOS%2012%2B%20%7C%20Windows%2010%2F11-4B5563)](#prerequisites)

[Screenshots](#screenshots) · [Features](#features) · [Security](#security--privacy) · [Architecture](#architecture) · [Getting Started](#getting-started) · [Development](#development--testing) · [Roadmap](#roadmap) · [Contributing](#contributing)

<br />

<img src="docs/screenshots/overview.webp" alt="Server overview: containers, images, host CPU and RAM, Docker disk usage, Compose stacks and recent events" width="920" />

</div>

---

## Why NEM Docker Kit?

Managing Docker hosts in production or homelabs usually forces a trade-off between juggling SSH terminals and deploying a web-based agent with extra ports, reverse proxies, and auth layers.

**NEM Docker Kit** takes a different approach:

- **Zero server-side agent** — Nothing to install, maintain, or upgrade on your servers. If you can SSH into a host and access Docker, you can manage it immediately.
- **No exposed Docker TCP socket** — All Engine API calls stay inside an encrypted SSH tunnel.
- **Native speed & low footprint** — Built with **Rust + Tauri 2** on the backend and **React + TypeScript** on the frontend.
- **Production-aware UX** — Fast keyboard navigation (`⌘K` / `Ctrl+K`), production-server safeguards, and built-in **English / Vietnamese** localization.

---

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/containers.webp" alt="Container list grouped by Compose project" /><br /><strong>Containers</strong>, grouped by Compose project</td>
    <td width="50%"><img src="docs/screenshots/container.webp" alt="Container page with streaming logs and live CPU, memory and network figures" /><br /><strong>Logs and live stats</strong> of a container</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/compose.webp" alt="Compose stack with its services and the compose file editor" /><br /><strong>Compose</strong>: edit files and run the stack</td>
    <td width="50%"><img src="docs/screenshots/forwards.webp" alt="Port forwards to containers and server addresses" /><br /><strong>Port forwarding</strong> to containers and services</td>
  </tr>
</table>

<sub>The desktop app on macOS, with its built-in sample data.</sub>

---

## Features

### Remote Connection & Transport
- **Multi-server workspace** organized into custom groups with connection status indicators and optional **Production** safety badges.
- **Flexible SSH authentication**: `ssh-agent`, private key files (with or without passphrase), and password auth.
- **Automatic transport negotiation**: prefers native SSH Unix-socket forwarding (`direct-streamlocal`) and automatically falls back to `docker system dial-stdio` when forwarding is disabled on the server.
- **Automatic reconnect** when a connection drops, with growing delays, until it is back or you stop it.
- **Step-by-step connection probe**: test TCP reachability, SSH host key verification, authentication, and Docker Engine access before saving a server.

### Docker Resource Management
- **Server Overview**: host OS, kernel, Docker & Compose versions, active transport, resource summary, and container health overview.
- **Containers**: filter and search, start/stop/restart/pause/unpause/remove, detailed inspection (ports, mounts, environment, networks), **live resource stats**, and **streaming logs**.
- **Docker Compose**: manage Compose stacks, inspect services, edit `compose.yml` with validation and automatic backups, and run stack lifecycle operations (`up`, `down`, `restart`, `pull`).
- **Images**: browse, pull (also from private registries, with logins kept in the OS keychain), inspect layers/metadata, remove, and prune unused images.
- **Volumes**: list, create, inspect mountpoints and attached containers, remove, and prune unused volumes.
- **Networks**: list, create (driver, subnet, gateway), connect/disconnect containers, inspect, remove, and prune unused networks.
- **Events**: follow real-time Docker daemon events or inspect recent time windows with resource/action filters and a detailed event inspector. Optionally install a small recorder container on the server that keeps the latest 1,000 important events in a volume, without the `exec` noise that fills the daemon's own memory.
- **Run a container**: a `docker run` form with ports, volumes and folders, environment variables, network, restart policy, command and resource limits. It pulls a missing image first, suggests the ports and volumes the image declares, warns about ports already in use, and can work in the background.
- **Container terminal**: open a shell in a running container (`docker exec`) from its page, its row menu, or the Command Palette, with an optional shell and user. It goes through the Docker Engine API, so the server needs no extra tools, and shares the terminal panel with SSH shells.
- **Container files**: browse a container's folders, preview text files, download files or whole folders, and upload files, with progress and cancel. It uses the Docker archive API (`docker cp`), so stopped containers work too.
- **Port forwarding**: open a port on your computer that leads to a container's port, published or not, or to any address the server can reach, over the app's SSH connection. Forwards are saved, open when their server connects, survive a reconnect, and only listen on `127.0.0.1`.
- **SSH terminal**: multi-tab interactive `xterm-256color` shells (up to 4 per server) docked under the current view (`Ctrl+\`` or Command Palette), reusing the app's SSH connection with search, maximize, font zoom, and background persistence while you browse other servers and screens.

### Productivity
- **Quick Search Command Palette (`⌘K` / `Ctrl+K`)**: jump straight to servers, views, containers, stacks, images, volumes, or networks from the keyboard.
- **Internationalization (i18n)**: switch seamlessly between **English (`en`)** and **Tiếng Việt (`vi`)** from the sidebar.

---

## Security & Privacy

NEM Docker Kit is designed to be **local-first** with no telemetry, no cloud sync, and strict credential hygiene:

- **Trust-On-First-Use (TOFU) Host Key Verification**: Server host keys are pinned in local SQLite (`known_hosts`). Unknown keys require explicit confirmation; changed keys are rejected before any credentials are sent.
- **OS Keychain Integration**: Passwords and SSH key passphrases are stored in **macOS Keychain** or **Windows Credential Manager** (service `lab.nem.dockerkit`). Unchecking *Save in Keychain* keeps secrets strictly in memory for the current session only.
- **Memory Zeroization & Redaction**: In-memory secrets are wrapped in `zeroize::Zeroizing<String>` and redacted from debug formatting and logs.
- **Private Keys Stay on Disk**: Private keys are never copied into the app database. On Unix systems, the app warns if a private key file has overly permissive permissions (other than `0600`).
- **Hardened Local Database**: `nem-docker-kit.db` is created with `0600` file permissions inside a `0700` data directory on Unix systems.

---

## Architecture

```mermaid
flowchart LR
  UI["React + TypeScript UI<br/>(Vite / Tauri WebView)"] <-->|Tauri IPC| App["apps/desktop/src-tauri<br/>AppState & Commands"]
  App --> Storage["nem-storage<br/>SQLite (profiles & known_hosts)"]
  App --> Secrets["nem-secrets<br/>OS Keychain / Session RAM"]
  App --> Remote["nem-remote<br/>Transport & Probe"]
  Remote --> SSH["nem-ssh<br/>russh client"]
  Remote --> Docker["nem-docker<br/>Hyper Engine API client"]
  SSH <-->|SSH Tunnel<br/>socket forward / dial-stdio| Host[("Remote Host<br/>/var/run/docker.sock")]
```

### Workspace Layout

| Path | Responsibility |
| --- | --- |
| `crates/nem-core` | Pure domain models (`ServerProfile`, containers, compose, images, volumes, networks, events) with no I/O |
| `crates/nem-docker` | `DockerApi` trait, HTTP-over-stream Engine API client (`hyper`), JSON parsers, and `MockDocker` |
| `crates/nem-ssh` | Async SSH client (`russh`): agent/key/password auth, host key verification, `exec`, and socket forwarding |
| `crates/nem-remote` | Combines `nem-ssh` + `nem-docker`, negotiates transport, and runs connection probes |
| `crates/nem-storage` | SQLite persistence with schema migrations for server profiles and trusted `known_hosts` |
| `crates/nem-secrets` | Cross-platform OS Keychain wrapper (`apple-native` / `windows-native`) and zeroized in-memory secret store |
| `apps/desktop/src` | React 19 + TypeScript UI, TanStack Query client, i18n locales, and browser mock API |
| `apps/desktop/src-tauri` | Tauri 2 desktop shell, session lifecycle management, and IPC command handlers |

---

## Getting Started

### Prerequisites

- **Rust** `1.92+` (Edition 2024) via [`rustup`](https://rustup.rs/)
- **Node.js** LTS + `npm`
- **macOS (`12+`)**: Xcode Command Line Tools (`xcode-select --install`)
- **Windows (`10/11`)**: WebView2 (preinstalled on Windows 10/11) and Visual Studio C++ Build Tools

### Run in Development

```bash
git clone https://github.com/BuiQuang26/nem-docker-kit.git
cd nem-docker-kit

cd apps/desktop
npm install
npm run tauri dev
```

#### Useful Development Modes

- **With sample servers in debug builds**:
  ```bash
  NEM_DEMO=1 npm run tauri dev
  ```
- **Frontend UI only in the browser** (uses TypeScript mock data at `http://localhost:1420`):
  ```bash
  cd apps/desktop
  npm run dev
  ```

### Build a Release Bundle

Prebuilt installers are not published: [releases](https://github.com/BuiQuang26/nem-docker-kit/releases) are source-only, so you build the app yourself. To build a specific release, check out its tag:

```bash
git clone --branch v0.2.1 --depth 1 https://github.com/BuiQuang26/nem-docker-kit.git
cd nem-docker-kit/apps/desktop
npm ci
npm run tauri build
```

This generates native installers under `target/release/bundle/`:
- **macOS**: `.app`, `.dmg`
- **Windows**: `.msi`, `.exe`

---

## Development & Testing

### Local Docker-in-Docker SSH Test Server

Requires Docker Desktop (or a local Docker daemon). The test harness spins up an isolated SSH + Docker-in-Docker server bound strictly to `127.0.0.1:2222` (user `deploy`), generating ephemeral SSH keys under `dev/test-server/keys/` (gitignored).

```bash
# Start test server and seed sample containers (e.g. shop-api, backup-nightly)
./dev/test-server/up.sh

# Simulate high-latency remote server (~100 ms RTT)
NETEM_DELAY=50ms ./dev/test-server/up.sh

# Disable SSH socket forwarding to exercise the dial-stdio fallback
ALLOW_FORWARDING=no ./dev/test-server/up.sh

# Stop and remove test server volumes
docker compose -f dev/test-server/compose.yml down -v
```

When keys exist under `dev/test-server/keys/`, debug builds automatically register a local **`test-server`** entry so you can connect immediately.

### Running Checks & Tests

These match the GitHub Actions CI workflow (`.github/workflows/ci.yml`):

```bash
# Rust formatting, lints, and unit tests
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Integration tests (requires ./dev/test-server/up.sh running)
cargo test -p nem-desktop -- --ignored

# Frontend typecheck and production bundle
cd apps/desktop && npm run build
```

### Connection Benchmark

Measure round-trip Docker Engine API latency over SSH:

```bash
cargo run --release -p nem-remote --example spike -- \
  --host 127.0.0.1 --port 2222 --user deploy \
  --key dev/test-server/keys/id_ed25519 --n 30
```

### Local App Data Locations

- **macOS**: `~/Library/Application Support/lab.nem.dockerkit/nem-docker-kit.db`
- **Windows**: `%APPDATA%\lab.nem.dockerkit\nem-docker-kit.db`

### Regenerating App Icons

App icons are generated from `apps/desktop/app-icon.png`:

```bash
cd apps/desktop
node scripts/make-icon.mjs
npm run tauri -- icon app-icon.png
```

---

## Roadmap

Planned features (some appear as *Coming soon* placeholders in the UI):

- [x] Interactive SSH terminal
- [x] Container terminal (`docker exec`)
- [x] Run Container wizard
- [x] Container file browser
- [x] SSH port forwarding manager
- [ ] Operation / activity audit log
- [ ] Application settings & preferences
- [ ] Linux desktop support (native keyring integration & packaging)
- [x] Optional retention of important Docker daemon events on the server

---

## Contributing

Contributions, bug reports, and feature ideas are welcome!

1. **Fork** the repository and create a topic branch from `main` (e.g. `feat/port-forwarding` or `fix/ssh-reconnect`).
2. Keep changes focused and ensure all local checks pass before opening a pull request:
   ```bash
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cd apps/desktop && npm run build
   ```
3. Read [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow and [SECURITY.md](SECURITY.md) for reporting vulnerabilities privately.
4. **Adding or updating translations**: UI strings live in [`apps/desktop/src/i18n/locales/en.json`](apps/desktop/src/i18n/locales/en.json) and [`apps/desktop/src/i18n/locales/vi.json`](apps/desktop/src/i18n/locales/vi.json). Please keep keys aligned across all locale files.

---

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
