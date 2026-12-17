# RCount Desktop

A free, open-source (MIT) app that reads a Canon camera's shutter count over USB or the camera's own Wi-Fi. Plug the camera in, switch it on, and press **Read shutter count**; or choose **Connect wirelessly** and follow the four steps. It is the desktop companion of <https://rcount.app> and shares its photo parser (`../parser`).

**[Download for Mac](https://github.com/WhiteAvocad0/rcount/releases/latest/download/RCount-Desktop-mac.dmg)** (macOS 11 or later, Apple silicon and Intel) · **[Download for Windows](https://github.com/WhiteAvocad0/rcount/releases/latest/download/RCount-Desktop-windows.exe)** (Windows 10 or 11, 64-bit) · [all releases](https://github.com/WhiteAvocad0/rcount/releases)

Status: version 1.0.2, released for Mac and Windows, and in the [Microsoft Store](https://apps.microsoft.com/detail/9PNQ74QM2HQM). Microsoft signs the Store version, so it opens without a warning; the downloads above are **unsigned** (see [Running an unsigned build](#running-an-unsigned-build)).

| Connect | Ready | Result |
|---|---|---|
| ![Waiting for a camera, with the four connection steps](../docs/screenshots/desktop-connect.png) | ![An EOS R5 connected and ready to read](../docs/screenshots/desktop-ready.png) | ![A total shutter count of 113,361 read from the newest photo, matching the camera's counter](../docs/screenshots/desktop-result.png) |

Tested on an EOS R5 (firmware 2.2.1), on a Mac and on a Windows PC: over USB the camera reported 114,000 total and 96,000 mechanical, and the newest photo on the card gave the exact total, 113,361. Over Wi-Fi the same camera gave the same counters as over USB, and the exact total from its newest photo, on a Mac on 16 December 2026. Wi-Fi was also tested on a Windows PC that day, but not yet on any other model.

## What it reads

- **From the camera, over USB (PTP) or its own Wi-Fi (PTP/IP)**: the counters the camera reports. Some models give an exact number; many mirrorless bodies round it up to the next 1,000.
- **From the newest photo on the card**: where a model writes the exact count into its CR3 or JPEG files, the app reads only the parts of that one photo that hold the metadata, through the camera, and shows the exact number.
- **From a photo you drop on the window**: the same parser as rcount.app.

Which camera gives which precision is listed in the app under **Cameras**; the source of that list is [`ui/support.js`](ui/support.js) (USB) and [`../parser/models.js`](../parser/models.js) (photos), with the research behind it in [`../research/canon-shuttercount-map.md`](../research/canon-shuttercount-map.md). "Tested" means confirmed on a real camera or photo; "expected" means taken from published research and not yet confirmed with RCount.

## Privacy

- **Read-only.** The app sends only PTP operations that read. It never changes a camera setting, and never writes to, deletes from or formats a card. Connecting over Wi-Fi leaves one trace: once you approve it on the camera, the camera remembers a computer named "RCount". You can delete that entry in the camera's Wi-Fi/Bluetooth connection menu.
- **Never on the internet.** No telemetry, no update check, no crash reporting, no remote fonts or scripts. The one thing that uses the network is reading over Wi-Fi: after you press **Connect**, the app asks your system which device runs the Wi-Fi you are on (on the camera's network, that is the camera) and connects to that private address only, on port 15740. It does not search the network, and it refuses addresses that are not private. If you are still on your usual Wi-Fi when you press Connect, that device is your router, which turns the connection down. macOS asks for your permission first. The page that draws the interface has no network access at all: its content security policy allows nothing but its own files and the local IPC channel to its eight commands: six camera commands (`list_cameras`, `read_camera`, `read_wifi_camera`, `cancel_wifi`, `read_photo_range`, `close_camera`), `app_info` (the app's version and the system's name and version, for a problem report) and `open_link`, which opens one of RCount's own pages (Buy Me a Coffee, the source code, rcount.app, a cross-check report or the problem form) in your default browser. The interface can only name one of those pages; it can never pass a web address.
- **Almost nothing is stored.** Two things are kept between runs: the chosen language and, once you have used Wi-Fi, a random number by which the camera recognises this copy of RCount. It says nothing about you or your computer and goes to the camera only. Readings, photo names and dates live in memory until the window closes. So does the session log behind **Report a problem**. There is no log file.
- **Serial number.** The app never shows a full serial number. A report leaves the serial out unless you tick the box, each time, and then includes only its last digits.
- **Reports.** **Copy report** puts a short report on the clipboard, as text or an image, and only when you press it. It contains the model, firmware, counts, the date of the photo the exact count came from (not its file name), the time of the reading and the list of read commands. Check it before you post it.
- **Report a problem.** On the error screen, under **Technical details** and in **About**. It shows a diagnostic report and sends nothing: the report is copied only when you press **Copy report**, and **Open the problem form** opens a [public form on GitHub](https://github.com/WhiteAvocad0/rcount/issues/new?template=desktop-problem.yml) in your browser, where you paste it yourself. The report holds the app version, the system and its version, the language, the last reading (model, firmware, counts, raw values, the photo's date and the read commands), the last error and a log of what the app did since it started (at most 200 lines). It has no serial number, no camera identifier, no photo file name and no file path.

One exception outside the app itself: on a Windows PC without the Microsoft Edge WebView2 runtime (some older Windows 10 installations), the **installer** downloads that runtime from Microsoft. Windows 11 already has it.

Security reports: see [`../SECURITY.md`](../SECURITY.md).

## Build from source

Requirements: [Rust](https://rustup.rs) (stable), Node.js 22 or later, and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your system (Xcode command line tools on macOS; MSVC build tools and WebView2 on Windows).

```
cd desktop
npm ci --ignore-scripts        # installs only the pinned Tauri CLI
npx tauri dev                  # run from source
npx tauri build -- --locked    # release bundles in src-tauri/target/release/bundle/
```

`--locked` builds exactly the crate versions in `src-tauri/Cargo.lock`. macOS produces `RCount Desktop.app` and a `.dmg`; Windows produces an NSIS installer (`.exe`) that installs for the current user, without administrator rights.

Checks, none of which touch a camera:

```
node scripts/copy-parser.mjs
cd src-tauri
cargo test --lib --locked
cargo clippy --all-targets --locked -- -D warnings
```

The UI can be previewed in a browser with canned data: see [`ui/README-preview.md`](ui/README-preview.md).

## Running an unsigned build

The builds are not signed with a developer certificate, so the operating system warns before the first start. Download only from this repository, and build from source if you would rather not trust a binary.

**macOS** (the app carries an ad-hoc signature only, and is not notarized)

- macOS 15 or later: open the app once and dismiss the warning, then go to **System Settings → Privacy & Security**, scroll to the message about RCount Desktop and choose **Open Anyway**.
- macOS 11 to 14: right-click (or Control-click) the app, choose **Open**, then **Open** again.
- Or remove the quarantine flag in Terminal: `xattr -dr com.apple.quarantine "/Applications/RCount Desktop.app"`

If Image Capture or Photos opens when the camera is connected, close it: only one app can talk to the camera at a time.

**Windows**

SmartScreen shows "Windows protected your PC". Choose **More info**, then **Run anyway**. The installer needs no administrator rights.

## Code signing of the downloads (not done; the owner's decision)

Signing removes the warnings above. It costs money, ties a legal identity to the builds, and puts secrets into the release process, so it is deliberately left undecided:

- **macOS**: an Apple Developer Program membership, a *Developer ID Application* certificate, and notarization of each build (Tauri reads `APPLE_SIGNING_IDENTITY`, plus `APPLE_API_KEY`/`APPLE_API_ISSUER`/`APPLE_API_KEY_PATH` or `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID`). The hardened runtime is already on; the app is not sandboxed and needs no entitlements for ImageCaptureCore outside the App Store.
- **Windows**: an OV or EV code-signing certificate, or a cloud signing service such as Azure Trusted Signing, configured under `bundle.windows` in `src-tauri/tauri.conf.json`. SmartScreen may still warn until a new certificate has built up reputation.

- **Microsoft Store**: an MSIX package that Microsoft signs after certification, with no certificate of ours. Live since December 2026: see [`msix/README.md`](msix/README.md).

Until then, the CI workflow (`../.github/workflows/desktop.yml`) uses no secrets. Its installers have names ending in `-unsigned`; the MSIX test package is signed only with a throwaway certificate made during the run.

## Layout

| Path | What |
|---|---|
| `src-tauri/src/` | Rust: PTP decoding, the macOS (ImageCaptureCore) and Windows (WPD) transports, the six commands |
| `src-tauri/tauri.conf.json`, `src-tauri/capabilities/` | Window, content security policy, permissions, bundle settings |
| `ui/` | The interface: plain HTML, CSS and ES modules, no build step, self-hosted font |
| `ui/festive.js`, `ui/festive.css` | The December look: on from 1 to 31 December by the computer's own date, off the rest of the year |
| `scripts/copy-parser.mjs` | Copies `../parser` into `ui/parser` before a build |
| `msix/`, `scripts/make-msix.ps1`, `scripts/msix-*.mjs` | Microsoft Store (MSIX) packaging: see [`msix/README.md`](msix/README.md) |

Canon and EOS are trademarks of Canon Inc. RCount is not affiliated with, endorsed by or sponsored by Canon.
