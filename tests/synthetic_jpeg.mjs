#!/usr/bin/env node
// Structural test of the JPEG path with a file built in memory:
// SOI, APP0, APP1 Exif (IFD0 -> ExifIFD -> Canon MakerNote -> CameraInfo), SOS.
// It proves the parser follows the documented layout. It is NOT evidence
// about real camera JPEGs; those are covered by tests/run_parser.mjs when
// JPEG samples are listed in research/samples.json.
//
//   node tests/synthetic_jpeg.mjs [--write FILE]
//
// --write saves the first synthetic file ("EOS R5", count 48215), so the
// example CLI can be tried without a camera.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import { readShutterCount } from '../parser/index.js';

function buildJpeg({ make = 'Canon', model, firmware = 'Firmware Version 1.3.1', count, offset, infoSize = 0x1000, withNote = true }) {
  const tiff = Buffer.alloc(0x3000);
  let heap = 0x200;                                   // out-of-line values go here
  const put = (bytes) => { const at = heap; bytes.copy(tiff, at); heap += bytes.length + (bytes.length & 1); return at; };
  const str = (s) => Buffer.from(s + '\0', 'latin1');
  const ifd = (at, entries) => {
    tiff.writeUInt16LE(entries.length, at);
    entries.forEach(([tag, type, cnt, value], i) => {
      const e = at + 2 + i * 12;
      tiff.writeUInt16LE(tag, e); tiff.writeUInt16LE(type, e + 2); tiff.writeUInt32LE(cnt, e + 4);
      tiff.writeUInt32LE(value, e + 8);
    });
  };
  tiff.write('II', 0, 'latin1'); tiff.writeUInt16LE(42, 2); tiff.writeUInt32LE(8, 4);

  const info = Buffer.alloc(infoSize);
  if (offset !== undefined) info.writeUInt32LE(count, offset);
  const fileInfo = Buffer.alloc(64); fileInfo.writeInt16LE(2, 46);   // ShutterMode: electronic
  const mk = str(make), md = str(model), fw = str(firmware), dt = str('2025:03:09 14:15:16');
  const EXIF = 0x60, NOTE = 0xa0;
  ifd(8, [[0x10f, 2, mk.length, put(mk)], [0x110, 2, md.length, put(md)], [0x8769, 4, 1, EXIF]]);
  const exif = [[0x9003, 2, dt.length, put(dt)]];
  if (withNote) exif.push([0x927c, 7, 0x100, NOTE]);
  ifd(EXIF, exif);
  ifd(NOTE, [[0x07, 2, fw.length, put(fw)], [0x0d, 7, info.length, put(info)], [0x93, 3, 32, put(fileInfo)]]);

  const body = Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), tiff.subarray(0, heap)]);
  const seg = (marker, data) => { const h = Buffer.alloc(4); h.writeUInt16BE(0xff00 | marker, 0); h.writeUInt16BE(data.length + 2, 2); return Buffer.concat([h, data]); };
  return Buffer.concat([Buffer.from([0xff, 0xd8]), seg(0xe0, Buffer.from('JFIF\0\x01\x01\0\0\x01\0\x01\0\0', 'latin1')), seg(0xe1, body), Buffer.from([0xff, 0xda, 0, 2]), Buffer.alloc(300000, 0x55)]);
}

const asFile = (b) => ({ size: b.length, slice: (s, e) => ({ arrayBuffer: async () => b.buffer.slice(b.byteOffset + s, b.byteOffset + Math.min(e, b.length)) }) });
const read = (opts) => readShutterCount(asFile(buildJpeg(opts)));

let r = await read({ model: 'Canon EOS R5', count: 48215, offset: 0x0af1 });
assert.deepEqual(
  [r.supported, r.shutterCount, r.make, r.model, r.firmware, r.dateTimeOriginal, r.shutterMode, r.fileType],
  [true, 48215, 'Canon', 'Canon EOS R5', '1.3.1', '2025-03-09 14:15:16', 'Electronic', 'JPEG']);
assert.ok(r.bytesRead <= 128 * 1024, 'only the head is read');

r = await read({ model: 'Canon EOS R6m2', count: 123456, offset: 0x0d29 });
assert.equal(r.shutterCount, 123456);

r = await read({ model: 'Canon EOS RP', firmware: 'Firmware Version 1.6.0', count: 777, offset: 0x0960 });
assert.equal(r.shutterCount, 777);
r = await read({ model: 'Canon EOS RP', firmware: 'Firmware Version 1.3.0', count: 777, offset: 0x0960 });
assert.equal(r.supported, false, 'RP firmware between 1.0.1 and 1.6.0 is not guessed');
assert.equal(r.shutterCount, null);

r = await read({ model: 'Canon EOS R7', count: 65535, offset: 0x0c93, infoSize: 4608 });
assert.equal(r.supported, false, 'R7 without the bb cc prefix is not guessed');

r = await read({ model: 'Canon EOS R5m2', count: 5, offset: 0x0af1 });
assert.equal(r.supported, false);
assert.match(r.reason, /R5 Mark II/);

r = await read({ model: 'Canon EOS 90D', count: 5, offset: 0x0af1 });
assert.equal(r.supported, false);
assert.match(r.reason, /DSLR/);

r = await read({ make: 'NIKON CORPORATION', model: 'NIKON Z 6', count: 5, offset: 0x0af1 });
assert.equal(r.supported, false);
assert.match(r.reason, /Only Canon/);

r = await read({ model: 'Canon EOS R5', count: 5, offset: 0x0af1, withNote: false });
assert.equal(r.supported, false);
assert.match(r.reason, /maker notes/);

r = await readShutterCount(asFile(Buffer.from('not a photo at all, just text')));
assert.equal(r.supported, false);
r = await readShutterCount(asFile(Buffer.alloc(0)));
assert.equal(r.supported, false);
r = await readShutterCount(asFile(buildJpeg({ model: 'Canon EOS R5', count: 9, offset: 0x0af1 }).subarray(0, 700)));
assert.equal(r.supported, false, 'truncated file gives a message, not a throw');
assert.equal(r.shutterCount, null);

// The same file through a real Blob, as the browser and examples/node-cli.mjs pass it.
const r5 = buildJpeg({ model: 'Canon EOS R5', count: 48215, offset: 0x0af1 });
r = await readShutterCount(new Blob([r5]));
assert.equal(r.shutterCount, 48215);

const w = process.argv.indexOf('--write');
if (w >= 0 && process.argv[w + 1]) fs.writeFileSync(process.argv[w + 1], r5);

console.log('synthetic JPEG checks passed');
