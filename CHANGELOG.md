# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is `0.x`, minor releases may contain breaking changes.

## [Unreleased]

### Added

- Port forwarding, from the sidebar or the Command Palette: ports on this
  computer (`127.0.0.1` only) that lead through a server's SSH connection to a
  container's port, published or not, or to any address the server can reach.
  They are saved, open when the server connects and stay open while it
  reconnects. The page shows their connections and why one failed. A program
  that stops reading for 10 seconds while data keeps coming is cut off, as it
  would hold up everything else on that server's connection.
- Registry logins: pull and run private images from Docker Hub, GHCR or any
  other registry. Log in from the Images screen, or straight from a pull that
  was refused, which is then tried again. Logins belong to one server and are
  checked before they are kept, in the OS keychain or until the app quits.
  Compose still uses the server's own `docker login`.
- Dropped connections come back by themselves: when the network fails, the
  server restarts or the computer wakes from sleep, the app tries again after
  1, 2, 4… up to every 30 seconds, also for servers that are not on screen, and
  returns to the page you were on. **Stop reconnecting** ends it. It gives up
  when the login is refused or the host key changed. Terminals end with the old
  connection; their tabs stay, to be started again.

## [0.2.1] - 2026-12-24

### Added

- Run a new container from the server header, an image's menu or page, or the
  Command Palette: image, name, ports, volumes and folders, environment
  variables, network, restart policy, command, entrypoint, memory and CPU
  limits, user, working directory and labels. Pulls the image when the server
  lacks it, and can go on in the background. A container that fails to start
  is removed again, so the form can be fixed and retried with the same name.
- Files tab on the container page: browse folders, preview text files, download
  a file or a folder (as `.tar`), and upload files. Existing files are only
  replaced after asking, and keep their mode and owner. Also works on stopped
  containers and images without a shell, more slowly. Transfers show their
  progress, can be cancelled, and go on while you use other screens.
- A second source for the Events screen: saved events. A small recorder
  container (`nem-events`), installed on a server only after asking, keeps the
  latest 1,000 important events in a volume, so the `exec` events of health
  checks no longer push them out. It records while the app is closed, is shared
  by everyone who uses the server, and also feeds the Overview. It uses the
  Docker socket, which amounts to root access on the server.

### Removed

- CPU and RAM columns in the container list, which never showed a value on a
  real server. Live usage stays on each container's Stats tab.

## [0.2.0] - 2026-12-24

### Added

- Interactive SSH terminal for connected servers: multi-tab PTY login shells
  (`xterm-256color`, up to 4 tabs per server) over the existing SSH session,
  docked under the main view with drag-resize, maximize/restore, hide-in-background,
  in-buffer search, clear, font zoom, `Ctrl+\`` shortcut, and Command
  Palette actions. Keeps running while switching servers or screens, can
  reconnect after the shell exits, and closes when the server disconnects.
  Demo servers get a built-in sample shell.
- Container terminal (`docker exec`): an interactive shell in a running
  container, opened from the container page, the row menu or the Command
  Palette. Picks `bash`, else `sh`, or the shell and user you choose. Opens as
  a tab next to the SSH shells (they share the limit of 4 per server); closing
  the tab also ends the shell inside the container.
- Vietnamese and CJK input methods work in the terminal on macOS: the built-in
  Telex/VNI and other system input methods, plus third-party ones such as EVKey
  and OpenKey.

## [0.1.0] - 2026-12-20

First public release.

### Added

- Connect to remote Docker hosts over SSH with no server-side agent: `ssh-agent`,
  private key (with or without passphrase) and password authentication.
- Automatic transport negotiation: Unix-socket forwarding, with fallback to
  `docker system dial-stdio`.
- Add/Edit server dialog with a step-by-step, cancelable connection probe.
- Server Overview screen.
- Containers: actions and a container detail page.
- Images: list, pull, remove, prune and image details.
- Volumes: list, create, remove, prune and volume details.
- Networks: list, create, remove, prune, connect and details.
- Compose: stacks, file editor with checks and backups, compose runs.
- Events screen with live following, filters and an event inspector.
- Quick search command palette (`⌘K` / `Ctrl+K`).
- SSH passwords and key passphrases stored in the OS keychain.
- English and Vietnamese UI.
- Builds from source on macOS (12+) and Windows (10/11).

[Unreleased]: https://github.com/BuiQuang26/nem-docker-kit/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/BuiQuang26/nem-docker-kit/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/BuiQuang26/nem-docker-kit/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/BuiQuang26/nem-docker-kit/releases/tag/v0.1.0
