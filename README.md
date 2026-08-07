# FlatForge

A daemon + browser extension (Chrome and Firefox) for managing Flatpak
applications.

## Structure

```
flatforge/
├── daemon/                       # Rust, axum, listens on 127.0.0.1:47821
│   ├── Cargo.toml
│   └── src/main.rs
├── extension/                    # Manifest V3, Chrome + Firefox
│   ├── manifest.json             # Chrome build (service_worker)
│   ├── manifest.firefox.json     # Firefox build (event page + gecko id)
│   ├── background.js
│   ├── popup.html
│   └── popup.js
├── packaging/
│   ├── PKGBUILD                  # Arch / AUR package
│   └── flatforge-daemon.service  # hardened systemd user unit
└── .github/workflows/build.yml   # builds .deb, .rpm, Arch pkg, extension zips/xpi
```

## Running the daemon locally

```bash
cd daemon
FLATFORGE_ALLOWED_ORIGINS="chrome-extension://<chrome_extension_ID>,moz-extension://<firefox_extension_ID>" \
  cargo run --release
```

You can list one or both origins, comma-separated, depending on which
browser build(s) you're testing. `FLATFORGE_ALLOWED_ORIGIN` (singular)
is still accepted for backwards compatibility with 0.1.0 configs.

The Chrome extension ID appears in `chrome://extensions` after loading
the unpacked `extension/` folder (with `manifest.json`) in developer
mode. For Firefox, load `about:debugging#/runtime/this-firefox` →
"Load Temporary Add-on" pointing at `extension/manifest.firefox.json`
(rename/copy it to `manifest.json` in a separate folder first, since
Firefox expects that exact filename).

## Protocol

| Method | Path         | Auth | Description                                        |
|--------|--------------|------|-----------------------------------------------------|
| GET    | `/status`    | no   | flatpak version, daemon liveness                    |
| GET    | `/handshake` | no*  | issues the token (protected by CORS)                |
| GET    | `/list`      | no   | installed applications                               |
| GET    | `/search?q=` | no   | search (via `flatpak search`), `q` is validated      |
| POST   | `/install`   | yes  | `{ "app_id": "..." }`, `app_id` is validated         |
| POST   | `/uninstall` | yes  | `{ "app_id": "..." }`, `app_id` is validated         |
| POST   | `/update`    | yes  | `{ "app_id": "" }` — empty = everything              |

\* `/handshake` doesn't check a token (there isn't one yet), but the
daemon's CORS policy only allows requests from an `Origin` listed in
`FLATFORGE_ALLOWED_ORIGINS`, so an arbitrary site can't reach it.

Invalid `app_id`/`q` values are rejected with `400 Bad Request` before
ever reaching `flatpak`, and every route is rate-limited (20 req/s,
burst of 10, per client) to blunt abuse from anything that manages to
reach the daemon locally.

## Packaging

- **Debian/Ubuntu**: `cd daemon && cargo deb` → `.deb` with a
  `flatpak` dependency and the systemd unit bundled in.
- **RPM (Fedora/openSUSE)**: `cd daemon && cargo generate-rpm` (after
  `cargo build --release`) → `.rpm` with the same layout.
- **Arch/AUR**: `packaging/PKGBUILD` builds `flatforge-daemon` from
  the tagged release tarball.
- **Extension**: the CI packages a Chrome-ready `.zip` and a
  Firefox `.xpi` (built with `web-ext`) from the two manifests above.

All four artifacts, plus the Debian/RPM/Arch packages, are built and
attached automatically to GitHub Releases — see
`.github/workflows/build.yml`.

## Known limitations (TODO)

- `flatpak search` requires the Flathub remote to be enabled on the
  user's machine (`flatpak remote-add flathub ...`) — the UI should
  check for this and prompt the user if it's missing.
- Port `47821` is hardcoded in the daemon and in both
  `manifest.json`/`manifest.firefox.json` (`host_permissions`) — a
  port conflict means changing all three places, or making the daemon
  autodiscoverable (e.g. writing the chosen port to the same runtime
  file next to the token, with the extension probing a few candidate
  ports via `fetch`).
- No install-progress reporting (streaming/percentages) — `/install`
  currently just blocks until `flatpak install` finishes.
- The systemd unit in `packaging/flatforge-daemon.service` is a user
  unit (`~/.config/systemd/user` after packaging installs it to
  `/usr/lib/systemd/user`); it isn't enabled automatically by any of
  the packages yet — start it manually with
  `systemctl --user enable --now flatforge-daemon`.

## License

GPL-3.0-only. See [LICENSE](LICENSE).