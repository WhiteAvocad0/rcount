// The camera backend: Tauri commands in the app, a mock in a plain browser.
//   list_cameras() -> [{ id, name, usbVendorId, usbProductId }]
//   read_camera({ id }) -> { status: 'ok', reading, photo } | { status: 'error', kind, message }
//     photo: null | { name, format, size, captured, slot, parseable, examined, objects, complete },
//     the newest photo found on the card (photoNote says why there is none). While photo.parseable the session stays open for
//   read_photo_range({ offset, length }) -> raw bytes (at most 16 MiB), then
//   close_camera().
//   read_wifi_camera() -> as read_camera, from the camera whose own Wi-Fi this
//     computer is on; waits for OK on the camera. cancel_wifi() ends that wait.
//   app_info() -> { version, os, arch, osVersion? }
// Every command is read-only; see src-tauri/src/lib.rs and count.rs.

export async function createBackend() {
  const invoke = window.__TAURI__?.core?.invoke;
  if (invoke) {
    return {
      preview: false,
      listCameras: () => invoke('list_cameras'),
      readCamera: (id) => invoke('read_camera', { id }),
      readWifiCamera: () => invoke('read_wifi_camera'),
      cancelWifi: () => invoke('cancel_wifi'),
      readPhotoRange: (offset, length) => invoke('read_photo_range', { offset, length }),
      closeCamera: () => invoke('close_camera'),
      // Opens one of RCount's own pages by name (coffee, repo, site, crosscheck, problem).
      openLink: (name) => invoke('open_link', { name }),
      // { version, os, arch, osVersion? }, for "Report a problem".
      appInfo: () => invoke('app_info'),
    };
  }
  // No Tauri. Canned data is for the browser preview only (README-preview.md):
  // a page served from this computer that asks for it with ?mock=NAME. Anything
  // else gets a backend that reads nothing, so the app can never show made-up
  // counts if Tauri's bridge is missing.
  const mock = new URLSearchParams(location.search).get('mock');
  const local = location.protocol === 'http:' && ['localhost', '127.0.0.1'].includes(location.hostname);
  if (mock && local) {
    const { createMock } = await import('./mock.js');
    return { preview: true, openLink: async (name, url) => { window.open(url, '_blank', 'noopener'); }, ...createMock(mock) };
  }
  const unavailable = async () => { throw new Error('the app could not reach its camera backend'); };
  return { preview: false, listCameras: unavailable, readCamera: unavailable, readWifiCamera: unavailable, cancelWifi: async () => {}, readPhotoRange: unavailable, closeCamera: async () => {}, openLink: unavailable, appInfo: unavailable };
}
