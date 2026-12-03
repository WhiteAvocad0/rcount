fn main() {
    // Declaring the app's commands makes them subject to the capability file:
    // only the windows listed in capabilities/default.json may call them, and
    // only the four named there. Without this, every app command is allowed
    // from every window and origin.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&["list_cameras", "read_camera", "read_photo_range", "close_camera"]),
    ))
    .expect("failed to run tauri-build");
}
