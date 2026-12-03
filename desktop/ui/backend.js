// The camera backend: Tauri commands in the app, a mock in a plain browser.
//   list_cameras() -> [{ id, name, usbVendorId, usbProductId }]
//   read_camera({ id }) -> { status: 'ok', reading, photo } | { status: 'error', kind, message }
//     photo: null | { name, format, size, captured, storage, parseable, examined, note },
//     the newest photo on the card. While photo.parseable the session stays open for
//   read_photo_range({ offset, length }) -> raw bytes (at most 16 MiB), then
//   close_camera().
// Every command is read-only; see src-tauri/src/lib.rs and count.rs.

export async function createBackend() {
  const invoke = window.__TAURI__?.core?.invoke;
  if (invoke) {
    return {
      preview: false,
      listCameras: () => invoke('list_cameras'),
      readCamera: (id) => invoke('read_camera', { id }),
      readPhotoRange: (offset, length) => invoke('read_photo_range', { offset, length }),
      closeCamera: () => invoke('close_camera'),
    };
  }
  // No Tauri: a browser preview with canned data (README-preview.md).
  const { createMock } = await import('./mock.js');
  return { preview: true, ...createMock(new URLSearchParams(location.search).get('mock')) };
}
