# WeaveLab

Local desktop tools for DataWeave, built with Rust + Tauri 2:

- **Playground:** run DataWeave scripts through your installed DataWeave CLI (`dw`), with no payload size limits.
- **Secure properties:** encrypt and decrypt Mule secure configuration properties, compatible with MuleSoft's Secure Properties Tool. Pure Rust, no Java needed.

> WeaveLab is not affiliated with or endorsed by MuleSoft or Salesforce. DataWeave and MuleSoft are trademarks of Salesforce, Inc.

The Fluent 2 UI (`web/index.html`), packaged as a native app. A Rust backend (`src-tauri/src/lib.rs`)
takes the place of `server.js`: it spawns your local `dw` CLI directly, with no HTTP server and no open port.

## Build / run

```bash
cd desktop
npm install          # Tauri CLI + local Monaco (the app works fully offline)
npm run dev          # dev window
npm run build        # release .app + .dmg in src-tauri/target/release/bundle/
```

You need Rust (stable) and Node 18+. On Windows you also need the WebView2 runtime and MSVC build tools; `npm run build` there produces an `.msi`/`.exe`.

## How it differs from the web version
- **Native dialogs** for Open, Save, Import, Export and Download output. **Drag and drop** gives the real file path: files over the editor limit become a *Local path* input that `dw` reads from disk, so nothing is copied. A dropped `.dwl` opens in the Script pane.
- A **Browse…** button next to *Local path* inputs.
- **Finding `dw`**: apps launched from Finder get a minimal PATH, so the backend also looks in `/opt/homebrew/bin`, `/usr/local/bin`, `~/.dw/bin`, `~/bin` and `~/.local/bin`. You can still set a full path in ⚙ Settings, or start the app with `DW_CLI`.
- macOS overlay title bar: the app bar is the title bar and can be dragged.
- Temp files are kept in `$TMPDIR/weavelab/<id>` and deleted when the app quits.

`web/index.html` is a copy of the playground's `index.html`, so this folder builds on its own. The page detects Tauri (`window.__TAURI__`); in a browser it talks to the Node server's HTTP API instead. If you change the UI in the parent project, copy it over again: `cp ../index.html web/index.html`.
Change the icon with `npm run icon` (source: `scripts/make-icon.mjs`).

## CI / releases

`.github/workflows/build.yml` builds the app on GitHub for **macOS (Apple Silicon, M1 and later)** and
**Windows (x64)** on every push and pull request. The installers are kept as workflow artifacts.
Pushing a version tag also publishes them as a GitHub Release:

```bash
git tag v1.0.0
git push origin v1.0.0
```

| macOS | Windows |
|---|---|
| `WeaveLab_<version>_aarch64.dmg` | setup `.exe` (no admin rights needed) and `.msi` |

The app isn't code-signed, so macOS and Windows show a warning the first time it's opened. It needs the DataWeave CLI (`dw`) installed.

## Secure Properties website

The Secure Properties tool also runs as a static website. It uses the same Rust code as the desktop app, compiled to WebAssembly, and everything happens in the browser: keys and values are never sent anywhere.

- `crates/secure-props`: the shared Rust code plus the jar-compatibility tests (`cd crates && cargo test -p secure-props`)
- `crates/secure-props-wasm`: the thin browser wrapper (only built for the website)
- `site/`: the page; `scripts/build-site.mjs` builds it into `site/dist`

Build it locally (one-time setup: `rustup target add wasm32-unknown-unknown` and `cargo install wasm-bindgen-cli --version 0.2.130`):

```bash
node scripts/build-site.mjs && python3 -m http.server -d site/dist 8765
```

`.github/workflows/pages.yml` tests, builds and publishes it to GitHub Pages on every push to `main` that changes it (repo Settings → Pages → Source: **GitHub Actions**).
