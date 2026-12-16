// Canned backend for the browser preview (README-preview.md). Never loaded in
// the app. Pick a scenario with ?mock=NAME; shapes match src-tauri/src/count.rs.

const LOG = [
  { operation: 'GetDeviceInfo()', code: '0x1001', response: '0x2001' },
  { operation: 'EosGetDeviceInfoEx()', code: '0x9108', response: '0x2001' },
  { operation: 'EosSetEventMode(0x1)', code: '0x9115', response: '0x2001' },
  { operation: 'EosGetEvent()', code: '0x9116', response: '0x2001' },
  { operation: 'EosSetEventMode(0x0)', code: '0x9115', response: '0x2001' },
];

const camera = (id, name, pid) => ({ id, name, usbVendorId: 0x04a9, usbProductId: pid });
const reading = (model, firmware, fields) => ({
  manufacturer: 'Canon Inc.', model, firmware, serialHint: '3817',
  total: null, mechanical: null, precision: null, source: null, rawWords: [], reason: null, log: LOG,
  ...fields,
});
const ok = (r) => ({ status: 'ok', reading: r });

const R5 = camera('mock-r5', 'Canon EOS R5', 0x32f4);
const R8 = camera('mock-r8', 'Canon EOS R8', 0x3319);
const R5II = camera('mock-r5ii', 'Canon EOS R5 Mark II', 0x3323);
const D5III = camera('mock-5d3', 'Canon EOS 5D Mark III', 0x3234);

// What the owner's EOS R5 answers over USB: 0xD167 = [16, 1, mechanical, total],
// both rounded up to the next 1,000 (menu: 95,595 / 113,356).
const r5Usb = () => reading('Canon EOS R5', '3-2.2.1', { total: 114000, mechanical: 96000, precision: 'thousands', source: '0xD167', rawWords: [16, 1, 96000, 114000] });

// A small JPEG with Canon maker notes, built here so read_photo_range has real
// bytes for the shared parser (the layout of tests/synthetic_jpeg.mjs).
function syntheticJpeg(model, count, offset) {
  const tiff = new Uint8Array(0x3000);
  const dv = new DataView(tiff.buffer);
  let heap = 0x200;
  const put = (bytes) => { const at = heap; tiff.set(bytes, at); heap += bytes.length + (bytes.length & 1); return at; };
  const str = (text) => Uint8Array.from(`${text}\0`, (c) => c.charCodeAt(0));
  const ifd = (at, entries) => {
    dv.setUint16(at, entries.length, true);
    entries.forEach(([tag, type, n, value], i) => {
      const e = at + 2 + i * 12;
      dv.setUint16(e, tag, true); dv.setUint16(e + 2, type, true); dv.setUint32(e + 4, n, true); dv.setUint32(e + 8, value, true);
    });
  };
  tiff.set([0x49, 0x49]); dv.setUint16(2, 42, true); dv.setUint32(4, 8, true);
  const info = new Uint8Array(0x1000);
  new DataView(info.buffer).setUint32(offset, count, true);
  const mk = str('Canon'); const md = str(model); const fw = str('Firmware Version 2.2.1'); const dt = str('2026:12:03 15:12:40');
  const EXIF = 0x60; const NOTE = 0xa0;
  ifd(8, [[0x10f, 2, mk.length, put(mk)], [0x110, 2, md.length, put(md)], [0x8769, 4, 1, EXIF]]);
  ifd(EXIF, [[0x9003, 2, dt.length, put(dt)], [0x927c, 7, 0x100, NOTE]]);
  ifd(NOTE, [[0x07, 2, fw.length, put(fw)], [0x0d, 7, info.length, put(info)], [0x93, 3, 32, put(new Uint8Array(64))]]);
  const exif = [0x45, 0x78, 0x69, 0x66, 0, 0, ...tiff.subarray(0, heap)];
  const seg = (marker, data) => [0xff, marker, (data.length + 2) >> 8, (data.length + 2) & 0xff, ...data];
  return Uint8Array.from([0xff, 0xd8, ...seg(0xe0, [0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]), ...seg(0xe1, exif), 0xff, 0xda, 0, 2, ...new Uint8Array(4096).fill(0x55)]);
}

// read_camera's `photo`: the newest photo on the card, read back in ranges.
const cardPhoto = (count) => {
  const bytes = syntheticJpeg('Canon EOS R5', count, 0x0af1);
  return {
    bytes,
    photo: { name: 'IMG_1234.JPG', format: 'JPEG', size: bytes.length, captured: '2026-12-03T15:12:40', storage: 0x00020001, slot: 2, parseable: true, examined: 64, objects: 1010, complete: false, note: 'Newest by capture date among the 64 most recent files examined (1010 on the cards).' },
  };
};
const withPhoto = (count) => {
  const card = cardPhoto(count);
  return { cameras: [R5], bytes: card.bytes, read: () => ({ ...ok(r5Usb()), photo: card.photo }) };
};

const SCENARIOS = {
  nocamera: { cameras: [] },
  // Rounded over USB, exact from the newest photo on the card, and they agree.
  'r5-photo': withPhoto(113356),
  // The card's newest photo is older than the camera's counter allows.
  'r5-stale': withPhoto(101204),
  // The card's newest photo counts more than the camera: not this camera's.
  'r5-other': withPhoto(120480),
  'r5-nophoto': { cameras: [R5], read: () => ({ ...ok(r5Usb()), photo: null, photoNote: 'The camera reports no memory card.' }) },
  // Rounded over USB and nothing in its photos.
  r5ii: { cameras: [R5II], read: () => ({ ...ok(reading('Canon EOS R5 Mark II', '3-1.1.1', { total: 31000, mechanical: 12000, precision: 'thousands', source: '0xD167', rawWords: [16, 1, 12000, 31000] })), photo: null }) },
  // Older DSLRs answer property 0xD1AC with the exact total.
  'dslr-exact': { cameras: [D5III], read: () => ({ ...ok(reading('Canon EOS 5D Mark III', '3-1.3.6', { total: 148302, precision: 'exact', source: '0xD1AC', rawWords: [148302] })), photo: null }) },
  thousands: { cameras: [R8], read: () => ({ ...ok(reading('Canon EOS R8', '3-1.4.0', { total: 114000, mechanical: 96000, precision: 'thousands', source: '0xD167', rawWords: [16, 1, 96000, 114000] })), photo: { name: 'IMG_0042.HIF', format: 'HEIF', size: 8211456, captured: '2026-12-03T14:02:11', storage: 0x00010001, slot: 1, parseable: false, examined: 12, objects: 12, complete: true, note: 'Newest of all 12 files on the camera\'s cards, by capture date. It is a HEIF file; the exact count can only be read from a CR3 or JPEG.' }, photoNote: null }) },
  unverified: { cameras: [R8], read: () => ok(reading('Canon EOS R8', '3-1.4.0', { total: 113356, mechanical: 95595, precision: 'unverified', source: '0xD167', rawWords: [16, 1, 95595, 113356] })) },
  nocount: { cameras: [camera('mock-m50', 'Canon EOS M50', 0x32d1)], read: () => ok(reading('Canon EOS M50', '3-1.0.2', { reason: 'The camera did not report a shutter counter over USB.' })) },
  multi: { cameras: [R5, D5III], read: (id) => SCENARIOS[id === 'mock-5d3' ? 'dslr-exact' : 'r5-nophoto'].read() },
  error: { cameras: [R5], read: () => ({ status: 'error', kind: 'busy', message: 'the camera is busy or in use by another app: the session is already open' }) },
  // A transport failure during the read arrives with the outer kind only.
  errorread: { cameras: [R5], read: () => ({ status: 'error', kind: 'transport', message: 'the camera did not answer in time' }) },
  // Nothing on USB: read over the camera's own Wi-Fi.
  wifi: { ...withPhoto(114065), cameras: [], wifi: () => ({ ...ok(reading('Canon EOS R5', '3-2.2.1', { total: 115000, mechanical: 97000, precision: 'thousands', source: '0xD167', rawWords: [16, 1, 97000, 115000] })), photo: cardPhoto(114065).photo }) },
  'wifi-blocked': { cameras: [], wifi: () => ({ status: 'error', kind: 'blocked', message: 'the system did not let RCount use the local network' }) },
  'wifi-notwaiting': { cameras: [], wifi: () => ({ status: 'error', kind: 'notWaiting', message: 'the device that runs this Wi-Fi is not waiting for a computer' }) },
  unsupported: { listError: 'not available on this platform' },
};
SCENARIOS.r5 = SCENARIOS['r5-photo'];

const wait = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });

export function createMock(name) {
  const scenario = Object.hasOwn(SCENARIOS, name) ? SCENARIOS[name] : SCENARIOS.nocamera;
  let cancelled = false;
  return {
    async listCameras() {
      await wait(120);
      if (scenario.listError) throw scenario.listError;
      return scenario.cameras;
    },
    async readCamera(id) {
      await wait(900);
      return scenario.read(id);
    },
    // Waits like a camera whose owner takes a moment to press OK.
    async readWifiCamera() {
      cancelled = false;
      for (let i = 0; i < 25; i += 1) {
        await wait(100);
        if (cancelled) return { status: 'error', kind: 'cancelled', message: 'cancelled' };
      }
      return scenario.wifi ? scenario.wifi() : { status: 'error', kind: 'noWifi', message: 'this computer is not on a Wi-Fi network that could be a camera\'s' };
    },
    async cancelWifi() { cancelled = true; },
    async readPhotoRange(offset, length) {
      await wait(150);
      return scenario.bytes.slice(offset, offset + length).buffer;
    },
    async closeCamera() {},
    // Not the app's: the preview has no version or system of its own to report.
    async appInfo() {
      return { version: 'preview', os: 'browser', arch: 'mock data' };
    },
  };
}
