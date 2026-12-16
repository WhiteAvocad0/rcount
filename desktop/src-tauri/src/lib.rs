//! RCount Desktop: reads a Canon camera's shutter count over USB or the
//! camera's own Wi-Fi, read-only.
//!
//! # Command contract (for desktop/ui)
//!
//! All commands are read-only towards the camera and its cards.
//!
//! ## `list_cameras()` -> `[{ id, name, usbVendorId, usbProductId }]`
//!
//! `id` is opaque and valid only while the app runs: pass it back to
//! `read_camera`, do not store or show it. It never contains a serial number.
//!
//! ## `read_camera({ id })`
//!
//! ```text
//! { status: "ok", reading, photo, photoNote } | { status: "error", kind, message }
//! ```
//!
//! `reading` is unchanged (count.rs `Reading`); its `log` now also lists the
//! operations of the photo lookup. `photo` is the newest still image found on
//! the camera's cards, or `null`:
//!
//! ```text
//! photo: null | {
//!   name: "5R5A0421.CR3",
//!   format: "CR3" | "JPEG" | "CR2" | "HEIF" | "CRW",
//!   size: 47123456,                  // bytes
//!   captured: "2026-12-03T14:05:09" | null,   // camera clock, no time zone
//!   storage: 131073,                 // PTP StorageID (0x00020001)
//!   slot: 2,                         // card slot (StorageID >> 16)
//!   parseable: true,                 // only CR3 and JPEG
//!   examined: 74,                    // objects whose description was read
//!   objects: 1010,                   // objects the camera listed
//!   complete: false,                 // examined == objects
//!   note: "Newest by capture date among ..."   // English; how it was chosen
//! }
//! photoNote: null | "The camera reports no memory card."   // why photo is null
//! ```
//!
//! "Newest" is a bounded heuristic, documented in photo.rs: at most 64
//! objects per card slot are examined (the highest object handles), and the
//! latest capture date among them wins. When `complete` is false, say "newest
//! photo found" rather than "last photo taken"; `examined`/`objects` let the UI
//! build its own localized sentence instead of showing `note`.
//!
//! When `photo.parseable` is true the camera session **stays open** for
//! `read_photo_range`. It closes on `close_camera`, on the next `read_camera`,
//! on any `read_photo_range` error, or after 20 s without a request. Always
//! call `close_camera()` when the parser is done (or gave up), so other apps
//! can use the camera again. In every other case (`photo` null, not parseable,
//! `status: "error"`) the session is already closed.
//!
//! ## `read_wifi_camera()` -> as `read_camera`
//!
//! The same reading from the camera whose own Wi-Fi network this computer has
//! joined (wifi/). Call it only when the user presses Connect: it is the one
//! command that uses the network, and only to reach that camera. It waits up to
//! two minutes for the user to press OK on the camera. `read_photo_range` and
//! `close_camera` then work as after `read_camera`. Extra error kinds: `noWifi`,
//! `noAnswer`, `notWaiting`, `blocked`, `notApproved`, `refused`, `protocol`
//! and `cancelled`.
//!
//! ## `cancel_wifi()` -> `null`
//!
//! Stops a `read_wifi_camera` that is still waiting for the camera; it then
//! answers with kind `cancelled`. Does nothing once the camera has accepted.
//!
//! ## `read_photo_range({ offset, length })` -> `ArrayBuffer`
//!
//! Raw bytes of that photo (a binary IPC response, not a JSON array): wrap in
//! `new Uint8Array(buf)`. This is the `load(start, end)` of parser/index.js
//! with `photo.size` as the file size.
//!
//! - `length` <= 16 MiB (parser MAX_BLOCK), else error `rangeTooLarge`.
//! - `offset + length` is clamped to `photo.size`; past the end gives 0 bytes.
//!   A camera may also answer short; check `byteLength`.
//! - At most 32 MiB in total (`totalExceeded`) and 32 calls (`tooManyReads`)
//!   per `read_camera`.
//! - Rejects with `{ kind, message }`. Kinds: `noPhotoOpen` (no session: never
//!   opened, closed, or idle for 20 s; run `read_camera` again), `rangeTooLarge`,
//!   `tooManyReads`, `totalExceeded`, `camera` (the camera refused the read),
//!   `transport` (USB/OS failure), `internal`. After any rejection the session
//!   is closed.
//!
//! ## `close_camera()` -> `null`
//!
//! Closes the session if one is open. Harmless when none is.
//!
//! ## `app_info()` -> `{ version, os, arch, osVersion? }`
//!
//! What a problem report says about the app and the computer: the app's
//! version, `os` ("macos" or "windows"), `arch` ("aarch64", "x86_64") and, on
//! macOS, the system's own version text. It reads nothing from a camera and
//! nothing that names the user or the computer.
//!
//! ## `open_link({ name })` -> `null`
//!
//! Opens one of RCount's own pages in the default browser. `name` is one of
//! the names in links.rs (`coffee`, `repo`, `site`, `crosscheck`, `problem`);
//! the webview can never pass a URL.

mod links;
pub mod count;
pub mod photo;
pub mod ptp;
pub mod transport;
pub mod wifi;
pub mod worker;

use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use wifi::Wifi;
use worker::Worker;

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum ReadResult {
    #[serde(rename_all = "camelCase")]
    Ok { reading: Box<count::Reading>, photo: Option<photo::Photo>, photo_note: Option<String> },
    Error(Failure),
}

/// A failed command, as the UI sees it.
#[derive(Serialize)]
struct Failure {
    kind: String,
    message: String,
}

impl Failure {
    /// Takes `kind` from the error's own serialized tag. A wrapped transport
    /// error reports its own kind (busy, timeout, disconnected, ...) so the UI
    /// can say something specific.
    fn of(e: impl std::fmt::Display + Serialize) -> Self {
        let v = serde_json::to_value(&e).ok();
        let tag = |v: &serde_json::Value| v.get("kind").and_then(|k| k.as_str()).map(String::from);
        let outer = v.as_ref().and_then(tag).unwrap_or_default();
        let kind = match (outer.as_str(), v.as_ref().and_then(|v| v.get("detail"))) {
            ("transport", Some(d)) => tag(d).unwrap_or(outer),
            _ => outer,
        };
        Self { kind, message: e.to_string() }
    }
    fn internal(e: impl std::fmt::Display) -> Self {
        Self { kind: "internal".into(), message: e.to_string() }
    }
}

/// Canon cameras the OS currently sees over USB.
#[tauri::command]
async fn list_cameras() -> Result<Vec<transport::Candidate>, String> {
    tauri::async_runtime::spawn_blocking(transport::list).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// Opens one camera, reads its counters and looks for the newest photo on its
/// cards. The session stays open only when that photo can be parsed.
#[tauri::command]
async fn read_camera(worker: State<'_, Arc<Worker>>, id: String) -> Result<ReadResult, Failure> {
    // The network is used by `read_wifi_camera` only.
    if id == wifi::CAMERA_ID {
        return Ok(ReadResult::Error(Failure::of(transport::TransportError::NoCamera)));
    }
    let worker = worker.inner().clone();
    Ok(read_result(tauri::async_runtime::spawn_blocking(move || worker.read_camera(id)).await))
}

/// The same reading over the camera's own Wi-Fi, after the user pressed Connect.
#[tauri::command]
async fn read_wifi_camera(app: AppHandle, worker: State<'_, Arc<Worker>>, wifi: State<'_, Arc<Wifi>>) -> Result<ReadResult, Failure> {
    if let Err(e) = wifi.prepare(app.path().app_data_dir().ok().as_deref()) {
        return Ok(ReadResult::Error(Failure::of(e)));
    }
    let worker = worker.inner().clone();
    Ok(read_result(tauri::async_runtime::spawn_blocking(move || worker.read_camera(wifi::CAMERA_ID.into())).await))
}

/// Stops waiting for the camera to accept the Wi-Fi connection.
#[tauri::command]
fn cancel_wifi(wifi: State<'_, Arc<Wifi>>) {
    wifi.cancel();
}

/// Failures are part of the result (`status: "error"`), never a rejection.
fn read_result(outcome: Result<worker::Outcome, tauri::Error>) -> ReadResult {
    match outcome {
        Err(e) => ReadResult::Error(Failure::internal(e)),
        Ok(worker::Outcome { reading: Err(e), .. }) => ReadResult::Error(Failure::of(e)),
        Ok(worker::Outcome { reading: Ok(reading), photo, photo_note }) => {
            ReadResult::Ok { reading: Box::new(reading), photo, photo_note }
        }
    }
}

/// Raw bytes of the photo found by the last `read_camera`.
#[tauri::command]
async fn read_photo_range(worker: State<'_, Arc<Worker>>, offset: u64, length: u64) -> Result<tauri::ipc::Response, Failure> {
    let worker = worker.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || worker.read_photo_range(offset, length))
        .await
        .map_err(Failure::internal)?
        .map_err(Failure::of)?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Closes the camera session if one is open.
#[tauri::command]
async fn close_camera(worker: State<'_, Arc<Worker>>) -> Result<(), Failure> {
    let worker = worker.inner().clone();
    tauri::async_runtime::spawn_blocking(move || worker.close_camera()).await.map_err(Failure::internal)
}

/// Opens one of RCount's own pages (by name, from a fixed list) in the
/// default browser.
#[tauri::command]
async fn open_link(name: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || links::open(&name)).await.map_err(|e| e.to_string())?
}

/// The app and the computer it runs on, for a problem report the user copies.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    os_version: Option<String>,
}

/// The system's version as it describes itself ("Version 15.1 (Build 24B83)").
/// Windows is left out: the web view's user agent already carries its version.
fn os_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    return Some(objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string());
    #[cfg(not(target_os = "macos"))]
    None
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo { version: env!("CARGO_PKG_VERSION"), os: std::env::consts::OS, arch: std::env::consts::ARCH, os_version: os_version() }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let wifi = Arc::new(Wifi::default());
    let network = wifi.clone();
    let open = move |id: &str| if id == wifi::CAMERA_ID { network.open() } else { transport::open(id) };
    tauri::Builder::default()
        .manage(wifi)
        .manage(Arc::new(Worker::spawn(open, worker::IDLE_CLOSE)))
        .invoke_handler(tauri::generate_handler![list_cameras, read_camera, read_wifi_camera, cancel_wifi, read_photo_range, close_camera, open_link, app_info])
        .run(tauri::generate_context!())
        .expect("error while running RCount Desktop");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_serialize_to_the_documented_shapes() {
        let failure = serde_json::to_value(ReadResult::Error(Failure::of(photo::PhotoError::RangeTooLarge))).unwrap();
        assert_eq!(failure["status"], "error");
        assert_eq!(failure["kind"], "rangeTooLarge");
        assert!(failure["message"].as_str().unwrap().contains("16 MiB"));
        let nested = Failure::of(photo::PhotoError::Transport(transport::TransportError::Disconnected));
        assert_eq!(nested.kind, "disconnected");
        assert_eq!(Failure::of(photo::PhotoError::NoPhotoOpen).kind, "noPhotoOpen");
        assert_eq!(Failure::of(count::ReadError::NotCanon).kind, "notCanon");
        let wifi = Failure::of(count::ReadError::Transport(transport::TransportError::NotWaiting));
        assert_eq!(wifi.kind, "notWaiting");
    }

    #[test]
    fn app_info_names_the_version_and_the_system() {
        let info = serde_json::to_value(app_info()).unwrap();
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
        assert!(info["version"].as_str().unwrap().split('.').count() == 3);
        assert!(!info["arch"].as_str().unwrap().is_empty());
        #[cfg(target_os = "macos")]
        {
            assert_eq!(info["os"], "macos");
            assert!(info["osVersion"].as_str().unwrap().chars().any(|c| c.is_ascii_digit()));
        }
        #[cfg(windows)]
        {
            assert_eq!(info["os"], "windows");
            assert!(info.get("osVersion").is_none());
        }
        // Only these fields: nothing that names the user or the computer.
        let keys: Vec<&str> = info.as_object().unwrap().keys().map(String::as_str).collect();
        assert!(keys.iter().all(|k| ["version", "os", "arch", "osVersion"].contains(k)));
    }
}
