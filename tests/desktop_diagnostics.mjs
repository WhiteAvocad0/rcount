// RCount Desktop's "Report a problem" text (desktop/ui/diagnostics.js): what
// it says, and above all what it must never say: a camera id, a photo's file
// name or a serial number.
import assert from 'node:assert/strict';
import { createSessionLog, withLog, problemReport, failureText } from '../desktop/ui/diagnostics.js';

let clock = 0;
const log = createSessionLog({ limit: 8, now: () => clock });
const ID = 'usb-token-7f3a9c';
const NAME = '5R5A0421.CR3';
const reading = {
  model: 'Canon EOS R5', firmware: '3-2.2.1', serialHint: '3817', total: 114000, mechanical: 96000,
  precision: 'thousands', source: '0xD167', rawWords: [16, 1, 96000, 114000], reason: null,
  log: [{ operation: 'GetDeviceInfo()', code: '0x1001', response: '0x2001' }],
};
const photo = { name: NAME, format: 'CR3', size: 47123456, captured: '2026-12-03T14:05:09', slot: 2, parseable: true, examined: 64, objects: 1010, note: 'Newest by capture date.' };
let fail = false;
const backend = withLog({
  listCameras: async () => { clock += 100; return [{ id: ID, name: 'Canon EOS R5', usbVendorId: 0x04a9, usbProductId: 0x32f4 }]; },
  readCamera: async () => {
    clock += 900;
    return fail ? { status: 'error', kind: 'busy', message: `could not open ${ID}` } : { status: 'ok', reading, photo, photoNote: null };
  },
  readWifiCamera: async () => ({ status: 'error', kind: 'notWaiting', message: 'not waiting' }),
  cancelWifi: async () => {},
  readPhotoRange: async () => { clock += 10; throw { kind: 'camera', message: `the camera refused ${NAME}` }; },
  closeCamera: async () => {},
  openLink: async () => {},
  appInfo: async () => ({ version: '1.0.1', os: 'macos', arch: 'aarch64', osVersion: 'Version 15.1 (Build 24B83)' }),
}, log);

const app = await backend.appInfo();
for (let i = 0; i < 40; i += 1) await backend.listCameras(); // polling takes one line
log.add('view', 'waiting -> found');
const ok = await backend.readCamera(ID);
await assert.rejects(backend.readPhotoRange(0, 65536));
await backend.closeCamera();
fail = true;
const bad = await backend.readCamera(ID);
await backend.openLink('problem', 'https://example.invalid/never-logged');
await backend.readWifiCamera();

const text = problemReport({
  app, userAgent: 'Mozilla/5.0 (test)', lang: 'en', systemLang: 'en-GB', view: 'error',
  reading: ok.reading, readingAt: 4900, card: { info: ok.photo, res: null, failed: true }, cardNote: null,
  photo: { supported: true, fileType: 'CR3', model: 'Canon EOS R5', firmware: '2.2.1', dateTimeOriginal: '2026-12-03 14:05:09', shutterMode: 'Mechanical', shutterCount: 113356 },
  photoAt: 0, error: { kind: bad.kind, message: bad.message }, errorAt: 5810, log,
});

for (const secret of [ID, NAME, '5R5A', '3817', 'example.invalid']) assert.ok(!text.includes(secret), `the report must not contain ${secret}`);
for (const part of [
  'This report has no serial number and no file names.',
  'Version: RCount Desktop 1.0.1', 'System: macos, aarch64, Version 15.1 (Build 24B83)', 'Language: en, system en-GB',
  'Model: Canon EOS R5', 'Firmware: 3-2.2.1', 'Precision: thousands', 'Source: 0xD167', 'Raw words: 16, 1, 96000, 114000',
  'Card photo: CR3, 47123456 bytes, slot 2, taken 2026-12-03T14:05:09, checked 64 of 1010 files', 'Card photo result: could not be read',
  'GetDeviceInfo() 0x1001 -> 0x2001', 'Result: count 113356',
  'Kind: busy', 'Message: could not open [hidden]',
  'list_cameras ok, 1 camera: Canon EOS R5 (100 ms) x40, last +4.0s',
  'read_camera ok, Canon EOS R5, precision thousands, total 114000, mechanical 96000, card photo CR3 (900 ms)',
  'read_photo_range error camera: the camera refused [hidden] (10 ms)',
  'read_camera error busy: could not open [hidden] (900 ms)',
  'open_link ok, problem', 'Connection: USB', 'read_wifi_camera error notWaiting: not waiting (0 ms)',
]) assert.ok(text.includes(part), `the report should say "${part}"\n${text}`);

// The log is bounded: the oldest lines go, and the report says how many.
assert.ok(text.includes('(older lines dropped: 1)'));
assert.ok(!text.includes('app_info ok'));

// Nothing read yet: still a report.
const empty = problemReport({ app: null, userAgent: '', lang: 'zh', view: 'waiting', log: createSessionLog({ now: () => 0 }) });
assert.ok(empty.includes('Version: unknown') && empty.includes('Last camera reading: none') && empty.includes('Last error: none'));

assert.equal(failureText('plain'), 'plain');
assert.equal(failureText(new Error('multi\nline')), 'multi line');
assert.equal(failureText(null), 'unknown error');

console.log('desktop diagnostics: ok');
