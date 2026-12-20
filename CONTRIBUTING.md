# Contributing to NEM Docker Kit

Thanks for your interest in improving NEM Docker Kit! Bug reports, feature
ideas, translations and pull requests are all welcome.

By participating you agree to follow our [Code of Conduct](CODE_OF_CONDUCT.md).
To report a security vulnerability, **do not open a public issue**; follow
[SECURITY.md](SECURITY.md) instead.

## Before you start

- **Bugs:** search existing issues first, then open one using the *Bug report*
  template. Include your OS, app version and the remote server's Docker version.
- **Features or larger changes:** open an issue (or a discussion) first so we can
  agree on the approach before you spend time on code.
- **Small fixes** (typos, docs, obvious bugs) can go straight to a pull request.

## Development setup

Prerequisites, dev modes and the local SSH + Docker-in-Docker test server are
described in the [README](README.md#getting-started). In short:

```bash
cd apps/desktop
npm install
npm run tauri dev
```

## Making a change

1. Fork the repository and create a topic branch from `main`,
   e.g. `feat/port-forwarding` or `fix/ssh-reconnect`.
2. Keep each pull request focused on one change.
3. Run the same checks as CI before pushing:

   ```bash
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   (cd apps/desktop && npm run build)
   ```

   If your change touches SSH or Docker transport, also run the integration
   tests against the local test server:

   ```bash
   ./dev/test-server/up.sh
   cargo test -p nem-desktop -- --ignored
   ```

4. Add an entry under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for any
   user-visible change.
5. Open a pull request and fill in the template.

### Commit messages

Write commit subjects in the imperative mood, in English, and keep them short
(about 72 characters), e.g. `Add the Volumes screen` or
`Fix reconnect after SSH timeout`. Explain the *why* in the body if it isn't obvious.

### Translations

UI strings live in `apps/desktop/src/i18n/locales/en.json` and
`apps/desktop/src/i18n/locales/vi.json`. Every key must exist in every locale
file. To add a new language, add a locale file with the same keys and register it
in the i18n setup.

### Security-sensitive code

Code in `crates/nem-ssh`, `crates/nem-secrets` and `crates/nem-remote` handles
credentials and remote access. Changes there need extra care: never log secrets,
keep sensitive buffers zeroized, and do not weaken host key verification.

## License of contributions

NEM Docker Kit is dual licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE). Unless you explicitly state otherwise, any
contribution intentionally submitted for inclusion in the work by you, as defined
in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.

## Releasing (maintainers)

1. Bump the version in `Cargo.toml` (`[workspace.package]`),
   `apps/desktop/package.json` and `apps/desktop/src-tauri/tauri.conf.json`,
   and the tag in the README's *Build a Release Bundle* section, then run
   `cargo check` so `Cargo.lock` updates.
2. Move the `[Unreleased]` entries in `CHANGELOG.md` under the new version with
   today's date, and update the compare links at the bottom.
3. Commit as `Release vX.Y.Z`, then tag and push:

   ```bash
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin main vX.Y.Z
   ```

4. The **Release** workflow checks that the tag matches the version fields and
   publishes a source-only GitHub Release, using the changelog section plus
   build-from-source instructions as the release notes. No installers are
   attached; GitHub adds the source archives automatically.
