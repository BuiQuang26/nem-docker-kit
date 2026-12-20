# Security Policy

NEM Docker Kit stores SSH credentials and gives remote access to Docker hosts,
so we take security reports seriously.

## Supported versions

Until 1.0, only the latest release receives security fixes.

| Version         | Supported |
| --------------- | --------- |
| latest `0.x`    | ✅        |
| older releases  | ❌        |

## Reporting a vulnerability

**Please do not report security vulnerabilities through public issues,
discussions or pull requests.**

Report privately through GitHub:
**[Report a vulnerability](https://github.com/BuiQuang26/nem-docker-kit/security/advisories/new)**
(repository → *Security* tab → *Report a vulnerability*).

Please include:

- the affected version and operating system,
- a description of the issue and its impact,
- steps to reproduce or a proof of concept,
- any suggested fix, if you have one.

## What to expect

- We aim to acknowledge reports within **3 business days**.
- We will confirm the issue, keep you informed of progress, and agree on a
  disclosure date with you, normally once a fixed release is available.
- With your permission we will credit you in the security advisory and the
  release notes.

## Scope

In scope: the desktop application and the crates in this repository, for
example credential storage, SSH host key verification, authentication, the
Docker API tunnel and the Tauri IPC surface.

Out of scope: vulnerabilities in Docker, OpenSSH or the operating system
themselves, and issues that require an already-compromised local machine.
