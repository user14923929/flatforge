# Changelog

## v0.1.1

### Added
- Firefox support: separate `extension/manifest.firefox.json`
  (event-page background, `browser_specific_settings.gecko.id`),
  cross-browser `background`/`popup` scripts via a
  `typeof browser !== "undefined" ? browser : chrome` alias.
- Daemon now accepts multiple allowed CORS origins via
  `FLATFORGE_ALLOWED_ORIGINS` (comma separated), so the Chrome and
  Firefox builds can both talk to the same daemon instance.
- Input validation: `app_id` is checked against a strict reverse-DNS
  allow-list pattern, and search queries are length- and
  control-character-checked, before ever reaching `flatpak`.
- Per-client rate limiting on every route (`tower_governor`, 20 req/s,
  burst of 10).
- Hardened systemd user unit (`packaging/flatforge-daemon.service`):
  `NoNewPrivileges`, `ProtectSystem=strict`, `PrivateDevices`,
  `RestrictAddressFamilies`, `MemoryDenyWriteExecute`, empty
  `CapabilityBoundingSet`, etc.
- `packaging/PKGBUILD` for Arch/AUR (`flatforge-daemon`).
- RPM packaging metadata (`cargo generate-rpm`) alongside the existing
  `cargo deb` metadata in `daemon/Cargo.toml`.
- CI/CD: dedicated jobs build and upload `.deb`, `.rpm`, Arch
  `.pkg.tar.zst`, a Chrome-ready `.zip`, and a Firefox `.xpi`
  (via `web-ext`); a `release` job attaches all of them to the
  GitHub Release automatically.

### Fixed
- `extension/popup.html` had `lang="ru"` left over from scaffolding —
  changed to `lang="en"` (all UI strings were already English).

### Backwards compatibility
- `FLATFORGE_ALLOWED_ORIGIN` (singular) is still read as a fallback
  if `FLATFORGE_ALLOWED_ORIGINS` isn't set.

## v0.1.0

Initial skeleton: Rust/axum daemon on `127.0.0.1:47821`, token-based
auth for mutating routes, Chrome Manifest V3 extension, `.deb`
packaging via `cargo deb`, basic GitHub Actions build.
