# FlatForge

A daemon + Chromium/Chrome extension for managing Flatpak applications.

## Structure

```
flatforge/
├── daemon/          # Rust, axum, listens on 127.0.0.1:47821
│   ├── Cargo.toml
│   └── src/main.rs
├── extension/        # Manifest V3
│   ├── manifest.json
│   ├── background.js
│   ├── popup.html
│   └── popup.js
└── .github/workflows/build.yml
```

## Running the daemon locally

```bash
cd daemon
FLATFORGE_ALLOWED_ORIGIN="chrome-extension://<extension_ID>" cargo run --release
```

The extension ID appears in `chrome://extensions` after loading the
unpacked `extension/` folder in developer mode.

## Protocol

| Method | Path         | Auth | Description                          |
|--------|--------------|------|----------------------------------------|
| GET    | `/status`    | no   | flatpak version, daemon liveness       |
| GET    | `/handshake` | no*  | issues the token (protected by CORS)   |
| GET    | `/list`      | no   | installed applications                 |
| GET    | `/search?q=` | no   | search (via `flatpak search`)          |
| POST   | `/install`   | yes  | `{ "app_id": "..." }`                  |
| POST   | `/uninstall` | yes  | `{ "app_id": "..." }`                  |
| POST   | `/update`    | yes  | `{ "app_id": "" }` — empty = everything|

\* `/handshake` doesn't check a token (there isn't one yet), but the
daemon's CORS policy only allows requests from the `Origin` set in
`FLATFORGE_ALLOWED_ORIGIN`, so an arbitrary site can't reach it.

## Known limitations of this skeleton (TODO)

- `flatpak search` requires the Flathub remote to be enabled on the
  user's machine (`flatpak remote-add flathub ...`) — the UI should
  check for this and prompt the user if it's missing.
- Port `47821` is hardcoded in both the daemon and `manifest.json`
  (`host_permissions`) — a port conflict means changing both places,
  or making the daemon autodiscoverable (e.g. writing the chosen
  port to the same runtime file next to the token, with the
  extension probing a few candidate ports via `fetch`).
- No systemd unit file — the daemon currently has to be started
  manually, or autostarted via a `.desktop` entry.
- No install-progress reporting (streaming/percentages) — `/install`
  currently just blocks until `flatpak install` finishes.


## License

GPL-3.0-or-later. See [LICENSE](LICENSE).