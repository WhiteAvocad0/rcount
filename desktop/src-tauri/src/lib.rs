//! RCount Desktop: reads a Canon camera's shutter count over USB, read-only.

pub mod count;
pub mod ptp;
pub mod transport;

use serde::Serialize;

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum ReadResult {
    Ok { reading: count::Reading },
    Error { kind: String, message: String },
}

fn err(e: impl std::fmt::Display + Serialize) -> ReadResult {
    let kind = serde_json::to_value(&e).ok().and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(String::from)).unwrap_or_default();
    ReadResult::Error { kind, message: e.to_string() }
}

/// Canon cameras the OS currently sees over USB.
#[tauri::command]
async fn list_cameras() -> Result<Vec<transport::Candidate>, String> {
    tauri::async_runtime::spawn_blocking(transport::list).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// Opens one camera, reads its counters, and closes the session.
#[tauri::command]
async fn read_camera(id: String) -> ReadResult {
    let joined = tauri::async_runtime::spawn_blocking(move || -> ReadResult {
        let mut s = match transport::open(&id) {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        match count::read(s.as_mut()) {
            Ok(reading) => ReadResult::Ok { reading },
            Err(e) => err(e),
        }
    })
    .await;
    joined.unwrap_or_else(|e| ReadResult::Error { kind: "internal".into(), message: e.to_string() })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![list_cameras, read_camera])
        .run(tauri::generate_context!())
        .expect("error while running RCount Desktop");
}
