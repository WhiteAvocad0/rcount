#!/usr/bin/env node
// Fuzz the in-browser parser with damaged and hostile files.
//
//   node tests/fuzz_parser.mjs [--cases 6000] [--seed 1] [--budget-ms 200] [--parser DIR]
//
// Seeds: the byte ranges the parser reads from each photo under samples/
// (opened read-only, treated as bytes, never executed), plus a JPEG and a CR3
// built in memory, so the test also runs where samples/ is absent.
//
// Every case must hold all of these:
//   - readShutterCount() resolves; it never throws or rejects
//   - at most MAX_STEPS bounds-checked reads (the parser's loop limit)
//   - at most MAX_READS file reads, each inside the file and <= MAX_BLOCK,
//     and <= MAX_TOTAL bytes held
//   - the result is well formed: short printable-ASCII strings, a count that
//     is a 32-bit unsigned integer, a reason whenever no count is shown
//   - it finishes inside the time budget (default 200 ms)
//
// No dependencies. Deterministic for a given --seed. Exit code 1 on any failure.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const opt = (name, def) => { const i = args.indexOf(`--${name}`); return i >= 0 && args[i + 1] ? args[i + 1] : def; };
const CASES = Number(opt('cases', 6000));
const SEED = Number(opt('seed', 1));
const BUDGET_MS = Number(opt('budget-ms', 200));
const PARSER_DIR = path.resolve(opt('parser', path.join(ROOT, 'parser')));

const parser = await import(pathToFileURL(path.join(PARSER_DIR, 'index.js')));
const reader = await import(pathToFileURL(path.join(PARSER_DIR, 'reader.js')));
const { readShutterCount, MAX_READS, MAX_BLOCK, MAX_TOTAL } = parser;
const MAX_STEPS = reader.MAX_STEPS ?? Infinity;   // absent in an unhardened parser

// Count every bounds-checked read without changing the parser.
let steps = 0;
const realChunk = reader.Buf.prototype.chunk;
reader.Buf.prototype.chunk = function (off, n) { steps++; return realChunk.call(this, off, n); };

// ---- deterministic random numbers ----
let state = SEED >>> 0;
function rnd() {   // mulberry32
  state = (state + 0x6d2b79f5) >>> 0;
  let t = state;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
const int = (n) => Math.floor(rnd() * n);
const pick = (a) => a[int(a.length)];

// ---- a file held as a few byte ranges; everything else reads as zero ----
// { size, chunks: [{ start, data: Uint8Array }] }
function fileLike(img) {
  const f = { size: img.size, slices: [] };
  f.slice = (start, end) => ({
    async arrayBuffer() {
      f.slices.push([start, end]);
      const s = Math.max(0, Math.min(start, img.size));
      const e = Math.max(s, Math.min(end, img.size));
      const out = new Uint8Array(e - s);
      for (const c of img.chunks) {
        const a = Math.max(s, c.start), b = Math.min(e, c.start + c.data.length);
        if (a < b) out.set(c.data.subarray(a - c.start, b - c.start), a - s);
      }
      return out.buffer;
    },
  });
  return f;
}
const clone = (img) => ({ size: img.size, chunks: img.chunks.map((c) => ({ start: c.start, data: c.data.slice() })) });
const whole = (u8) => ({ size: u8.length, chunks: [{ start: 0, data: u8 }] });

// ---- seeds from samples/ : only the ranges the parser itself reads ----
function sampleSeed(p) {
  const size = fs.statSync(p).size;
  const fd = fs.openSync(p, 'r');
  try {
    const got = [];
    const disk = {
      size,
      slice: (start, end) => ({
        async arrayBuffer() {
          const n = Math.max(0, Math.min(end, size) - start);
          const b = Buffer.alloc(n);
          fs.readSync(fd, b, 0, n, start);
          got.push({ start, data: new Uint8Array(b) });
          return b.buffer.slice(b.byteOffset, b.byteOffset + n);
        },
      }),
    };
    return readShutterCount(disk).then(() => ({ size, chunks: got }), () => ({ size, chunks: got }))
      .finally(() => fs.closeSync(fd));
  } catch (e) { fs.closeSync(fd); throw e; }
}

function listSamples(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const d of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, d.name);
    if (d.isDirectory()) listSamples(p, out);
    else if (d.isFile() && /\.(cr3|jpe?g)$/i.test(d.name)) out.push(p);
  }
  return out.sort();
}

// ---- seeds built in memory ----
const enc = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0) & 0xff);
function cat(...parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) { out.set(p, o); o += p.length; }
  return out;
}
const u16le = (v) => Uint8Array.of(v & 255, (v >>> 8) & 255);
const u32le = (v) => Uint8Array.of(v & 255, (v >>> 8) & 255, (v >>> 16) & 255, (v >>> 24) & 255);
const u32be = (v) => Uint8Array.of((v >>> 24) & 255, (v >>> 16) & 255, (v >>> 8) & 255, v & 255);
const u64be = (v) => cat(u32be(Math.floor(v / 4294967296)), u32be(v >>> 0));

// A little-endian IFD at `at` (offset from the TIFF header). Values longer
// than 4 bytes go right after the table. entries: [tag, type, count, bytes].
function ifd(at, entries) {
  let dataAt = at + 2 + entries.length * 12 + 4;
  const table = [u16le(entries.length)], data = [];
  for (const [tag, type, count, bytes] of entries) {
    table.push(u16le(tag), u16le(type), u32le(count));
    if (bytes.length <= 4) table.push(cat(bytes, new Uint8Array(4 - bytes.length)));
    else { table.push(u32le(dataAt)); data.push(bytes); dataAt += bytes.length; }
  }
  return cat(...table, u32le(0), ...data);
}
const str = (s) => enc(`${s}\0`);

function cameraInfo(len, offset, count) {
  const b = new Uint8Array(len);
  b.set(u32le(count), offset);
  return b;
}

// Canon EOS R5 JPEG: IFD0 -> ExifIFD -> MakerNote -> CameraInfo.
function buildJpeg({ model = 'Canon EOS R5', make = 'Canon', count = 12345 } = {}) {
  const info = cameraInfo(0x0b00, 0x0af1, count);
  const mk = str(make), md = str(model);
  const ifd0 = (exifAt) => ifd(8, [[0x10f, 2, mk.length, mk], [0x110, 2, md.length, md], [0x8769, 4, 1, u32le(exifAt)]]);
  const exifAt = 8 + ifd0(0).length;
  const date = str('2026:01:02 03:04:05');
  const exif = (noteAt, noteLen) => ifd(exifAt, [[0x9003, 2, date.length, date], [0x927c, 7, noteLen, u32le(noteAt)]]);
  const noteAt = exifAt + exif(0, 0).length;
  const fw = str('Firmware Version 1.8.1');
  const note = ifd(noteAt, [[0x07, 2, fw.length, fw], [0x0d, 7, info.length, info]]);
  const tiff = cat(enc('II'), u16le(42), u32le(8), ifd0(exifAt), exif(noteAt, note.length), note);
  const app1 = cat(enc('Exif\0\0'), tiff);
  return cat(Uint8Array.of(0xff, 0xd8, 0xff, 0xe1, (app1.length + 2) >> 8, (app1.length + 2) & 255), app1,
    Uint8Array.of(0xff, 0xda, 0, 2, 0xff, 0xd9));
}

const box = (type, ...payload) => { const p = cat(...payload); return cat(u32be(p.length + 8), enc(type), p); };
const CANON_UUID = Uint8Array.of(0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48);
const tiffOf = (entries) => cat(enc('II'), u16le(42), u32le(8), ifd(8, entries));

// Canon EOS R5 CR3 with the given CTMD sample placed in mdat.
function buildCr3({ model = 'Canon EOS R5', ctmd, tail = new Uint8Array(0) } = {}) {
  const mk = str('Canon'), md = str(model), date = str('2026:01:02 03:04:05'), fw = str('Firmware Version 1.8.1');
  const cmt1 = box('CMT1', tiffOf([[0x10f, 2, mk.length, mk], [0x110, 2, md.length, md]]));
  const cmt2 = box('CMT2', tiffOf([[0x9003, 2, date.length, date]]));
  const cmt3 = box('CMT3', tiffOf([[0x07, 2, fw.length, fw]]));
  const ftyp = box('ftyp', enc('crx '), u32be(1), enc('crx isom'));
  const moovFor = (offset) => box('moov',
    box('uuid', CANON_UUID, cmt1, cmt2, cmt3),
    box('trak', box('mdia', box('minf', box('stbl',
      box('stsd', u32be(0), u32be(1), u32be(16), enc('CTMD')),
      box('stsz', u32be(0), u32be(ctmd.length), u32be(1)),
      box('co64', u32be(0), u32be(1), u64be(offset)))))));
  const offset = ftyp.length + moovFor(0).length + 8;
  return cat(ftyp, moovFor(offset), box('mdat', ctmd), tail);
}

// One CTMD record of type 8 holding one MakerNotes block with CameraInfo.
function ctmdRecord(count = 54321) {
  const info = cameraInfo(0x0b00, 0x0af1, count);
  const block = tiffOf([[0x0d, 7, info.length, info]]);
  const blocks = cat(u32le(block.length + 8), u32le(0x927c), block);
  return cat(u32le(blocks.length + 12), u16le(8), new Uint8Array(6), blocks);
}

// ---- hostile files aimed at one weakness each ----
const HOSTILE = {
  // Many tiny MakerNotes blocks that all point at one shared 1024-entry IFD:
  // quadratic work and memory unless the parser caps it.
  ctmdIfdBomb() {
    const n = 20000 + int(40000);
    const recLen = 12 + n * 16;
    const blocks = new Uint8Array(n * 16);
    for (let i = 0; i < n; i++) {
      const p = 12 + i * 16;                       // block start inside the record
      blocks.set(cat(u32le(16), u32le(0x927c), enc('II'), u16le(42), u32le(recLen - (p + 8))), i * 16);
    }
    const bigIfd = new Uint8Array(2 + 1024 * 12);
    bigIfd.set(u16le(1024));
    for (let i = 0; i < 1024; i++) bigIfd.set(u16le(0x4000 + i), 2 + i * 12);
    return buildCr3({ ctmd: cat(u32le(recLen), u16le(8), new Uint8Array(6), blocks, bigIfd) });
  },
  // A megabyte of 8-byte boxes before moov.
  tinyBoxes() {
    const n = 20000 + int(100000);
    const junk = new Uint8Array(n * 8);
    for (let i = 0; i < n; i++) junk.set(cat(u32be(8), enc('free')), i * 8);
    const good = buildCr3({ ctmd: ctmdRecord() });
    return cat(good.subarray(0, 24), junk, good.subarray(24));
  },
  // Box sizes that are zero, one (64-bit size follows), huge or below the header.
  boxSizes() {
    const good = buildCr3({ ctmd: ctmdRecord() });
    const at = pick([24, 32, 56]);
    good.set(pick([u32be(0), u32be(1), u32be(7), u32be(0xffffffff), u32be(0x7fffffff)]), at);
    if (rnd() < 0.5) good.set(cat(u32be(pick([0, 1, 0x001fffff, 0xffffffff])), u32be(pick([0, 16, 0xffffffff]))), at + 8);
    return good;
  },
  // CTMD sample offset and size pointing far away or past the end.
  ctmdPointers() {
    const good = buildCr3({ ctmd: ctmdRecord(), tail: new Uint8Array(int(3) * 1048576) });
    const find = (t) => { for (let i = 0; i < good.length - 4; i++) if (good[i] === t.charCodeAt(0) && good[i + 1] === t.charCodeAt(1) && good[i + 2] === t.charCodeAt(2) && good[i + 3] === t.charCodeAt(3)) return i; return -1; };
    const big = [0, 1, 12, 0x10000, 0xffffff, 0x1000000, 0x1000001, 0x7fffffff, 0xffffffff, good.length, good.length - 1];
    if (rnd() < 0.7) good.set(u32be(pick(big)), find('stsz') + 8);
    if (rnd() < 0.7) good.set(cat(u32be(pick([0, 0, 0, 1, 0x1fffff, 0xffffffff])), u32be(pick(big))), find('co64') + 12);
    return good;
  },
  // Markup, control and bidi characters in the Model string, and a huge count.
  hostileStrings() {
    const s = pick(['<img src=x onerror=alert(1)>', '"><script>alert(1)</script>', 'Canon EOS R5‮GNP.exe', 'Canon EOS R5\r\n\x1b[31m', `${'A'.repeat(70000)}`, 'javascript:alert(1)', '&lt;b&gt;']);
    const j = buildJpeg({ model: rnd() < 0.5 ? s : `Canon EOS R5${s}`, make: rnd() < 0.5 ? 'Canon' : s });
    return j.length <= 65535 ? j : buildCr3({ model: s, ctmd: ctmdRecord() });
  },
  // An IFD entry that claims a multi-gigabyte string.
  hugeString() {
    const j = buildJpeg();
    const dv = new DataView(j.buffer);
    dv.setUint32(12 + 8 + 2 + 12 + 4, pick([0x7fffffff, 0xffffffff, 0x1000000, 65536]), true);   // Model count
    if (rnd() < 0.5) dv.setUint32(12 + 8 + 2 + 12 + 8, pick([0, 8, 0xfffffff0, 0x7fffffff]), true);
    return cat(j, new Uint8Array(int(4) * 1048576));
  },
  // 0xFF fill bytes for as long as the reader will follow them.
  jpegFill() {
    const b = new Uint8Array(200000 + int(2000000)).fill(0xff);
    b[1] = 0xd8;
    return b;
  },
  // Thousands of 4-byte JPEG segments.
  jpegSegments() {
    const n = 50000 + int(250000);
    const b = new Uint8Array(2 + n * 4);
    b[0] = 0xff; b[1] = 0xd8;
    for (let i = 0; i < n; i++) b.set([0xff, 0xe0 + (i & 15), 0, 2], 2 + i * 4);
    return b;
  },
  // The ExifIFD pointer leads back to IFD0, or the MakerNote to itself.
  ifdCycle() {
    const j = buildJpeg();
    const dv = new DataView(j.buffer);
    dv.setUint32(12 + 8 + 2 + 24 + 8, pick([8, 0, 4, 0xffffffff]), true);
    return j;
  },
  // IFDs with the largest accepted and just-too-large entry counts.
  ifdCounts() {
    const j = cat(buildJpeg(), new Uint8Array(20000));
    new DataView(j.buffer).setUint16(12 + 8, pick([1024, 1025, 65535, 0]), true);
    return j;
  },
  empty() { return new Uint8Array(int(16)); },
  magicOnly() { return rnd() < 0.5 ? cat(u32be(int(64)), enc('ftypcrx '), new Uint8Array(int(64))) : Uint8Array.of(0xff, 0xd8, 0xff, int(256), int(256), int(256)); },
};

// ---- mutations ----
const INTERESTING = [0, 1, 2, 7, 8, 12, 16, 255, 256, 1024, 1025, 65535, 65536, 0x7fffffff, 0x80000000, 0xfffffff0, 0xffffffff];
const NAMES = ['moov', 'uuid', 'trak', 'mdia', 'minf', 'stbl', 'stsd', 'stsz', 'stco', 'co64', 'CMT1', 'CMT2', 'CMT3', 'CTMD', 'mdat', 'ftyp', 'Exif', 'II*\0', 'MM\0*'];

function findAll(data, name, limit = 64) {
  const out = [], c = enc(name);
  for (let i = 0; i + 4 <= data.length && out.length < limit; i++) {
    if (data[i] === c[0] && data[i + 1] === c[1] && data[i + 2] === c[2] && data[i + 3] === c[3]) out.push(i);
  }
  return out;
}

function put32(data, at, v) {
  if (at < 0 || at + 4 > data.length) return;
  data.set(rnd() < 0.5 ? u32be(v) : u32le(v), at);
}

function mutate(seed) {
  const img = clone(seed);
  const rounds = 1 + int(4);
  for (let r = 0; r < rounds; r++) {
    const c = pick(img.chunks);
    const d = c.data;
    if (!d.length) continue;
    // Metadata sits at the front of a chunk; aim most changes there.
    const near = () => (rnd() < 0.7 ? int(Math.min(d.length, 49152)) : int(d.length));
    switch (int(8)) {
      case 0: d[near()] ^= 1 << int(8); break;
      case 1: { const at = near(); for (let i = 0; i < 1 + int(16) && at + i < d.length; i++) d[at + i] = int(256); break; }
      case 2: put32(d, near() & ~3, pick(INTERESTING)); break;
      case 3: put32(d, near(), rnd() < 0.5 ? img.size - int(64) : int(img.size + 1)); break;
      case 4: {   // a size or offset field next to a known structure name
        const hits = findAll(d, pick(NAMES));
        if (hits.length) put32(d, pick(hits) + pick([-4, 4, 8, 12, 16, 20]), pick(INTERESTING));
        break;
      }
      case 5: { const at = near(), n = 1 + int(64); d.fill(pick([0, 0xff, int(256)]), at, Math.min(d.length, at + n)); break; }
      case 6: {   // copy one stretch over another
        const from = near(), to = near(), n = 1 + int(256);
        d.copyWithin(to, from, Math.min(d.length, from + n));
        break;
      }
      case 7: {   // cut the file short
        img.size = rnd() < 0.5 ? int(img.size + 1) : int(Math.min(img.size, 200000) + 1);
        break;
      }
    }
  }
  return img;
}

function randomFile() {
  const n = pick([0, 1, 3, 4, 11, 12, 64, 4096, 131072, 131073, 300000]);
  const b = new Uint8Array(n);
  for (let i = 0; i < n; i++) b[i] = int(256);
  const kind = int(3);
  if (kind === 1 && n >= 12) b.set(enc('ftypcrx '), 4);
  if (kind === 2 && n >= 2) { b[0] = 0xff; b[1] = 0xd8; }
  return whole(b);
}

// ---- checks ----
const PRINTABLE = /^[\x20-\x7e]*$/;
function checkResult(res, f) {
  const bad = [];
  const isStr = (v, max) => v === null || (typeof v === 'string' && v.length <= max && PRINTABLE.test(v));
  if (!res || typeof res !== 'object') return ['result is not an object'];
  if (typeof res.supported !== 'boolean') bad.push('supported is not a boolean');
  for (const k of ['make', 'model', 'firmware', 'dateTimeOriginal', 'shutterMode', 'fileType']) {
    if (!isStr(res[k], 128)) bad.push(`${k} is not a short printable string`);
  }
  if (res.reason !== null && (typeof res.reason !== 'string' || res.reason.length > 400 || !PRINTABLE.test(res.reason.replace(/[’—…]/g, '')))) {
    bad.push('reason is not a short printable string');
  }
  if (res.supported) {
    if (!Number.isInteger(res.shutterCount) || res.shutterCount < 0 || res.shutterCount > 0xffffffff) bad.push('count is not a 32-bit unsigned integer');
    if (typeof res.counts !== 'string' || !res.model) bad.push('supported result without model or counts text');
  } else {
    if (res.shutterCount !== null) bad.push('unsupported result carries a count');
    if (!res.reason) bad.push('unsupported result without a reason');
  }
  if (f.slices.length > MAX_READS) bad.push(`${f.slices.length} file reads (limit ${MAX_READS})`);
  let held = 0;
  for (const [s, e] of f.slices) {
    if (!Number.isSafeInteger(s) || !Number.isSafeInteger(e) || s < 0 || e < s || e > f.size) bad.push(`read ${s}-${e} outside the file (${f.size} bytes)`);
    if (e - s > MAX_BLOCK) bad.push(`read of ${e - s} bytes (limit ${MAX_BLOCK})`);
    held += Math.max(0, e - s);
  }
  if (held > MAX_TOTAL) bad.push(`${held} bytes held (limit ${MAX_TOTAL})`);
  if (res.bytesRead !== held) bad.push(`bytesRead ${res.bytesRead} differs from the ${held} bytes actually read`);
  if (steps > MAX_STEPS + 1) bad.push(`${steps} parser steps (limit ${MAX_STEPS})`);
  return bad;
}

async function timed(img) {
  const f = fileLike(img);
  steps = 0;
  const t0 = performance.now();
  let res, thrown = null;
  try { res = await readShutterCount(f); } catch (e) { thrown = e; }
  return { f, res, thrown, ms: performance.now() - t0, steps };
}

const stats = { cases: 0, failed: 0, slow: 0, maxMs: 0, maxSteps: 0, supported: 0, byKind: {}, reasons: new Map() };
const failures = [];

async function run(kind, img) {
  let r = await timed(img);
  // A slow run is repeated before it counts, so a GC pause is not reported as a hang.
  if (!r.thrown && r.ms > BUDGET_MS) { const again = await timed(img); if (again.ms < r.ms) r = again; }
  stats.cases++;
  stats.byKind[kind] = (stats.byKind[kind] || 0) + 1;
  stats.maxMs = Math.max(stats.maxMs, r.ms);
  stats.maxSteps = Math.max(stats.maxSteps, r.steps);
  const bad = r.thrown ? [`threw ${r.thrown && r.thrown.name}: ${r.thrown && r.thrown.message}`] : checkResult(r.res, r.f);
  if (r.ms > BUDGET_MS) { bad.push(`took ${r.ms.toFixed(0)} ms (budget ${BUDGET_MS} ms)`); stats.slow++; }
  if (!r.thrown && r.res) {
    if (r.res.supported) stats.supported++;
    else { const k = String(r.res.reason).slice(0, 60); stats.reasons.set(k, (stats.reasons.get(k) || 0) + 1); }
  }
  if (bad.length) {
    stats.failed++;
    if (failures.length < 20) failures.push({ n: stats.cases, kind, size: img.size, bad });
  }
}

// ---- main ----
const sampleFiles = listSamples(path.join(ROOT, 'samples'));
const seeds = [];
for (const p of sampleFiles) seeds.push(await sampleSeed(p));
const realSeeds = seeds.length;
seeds.push(whole(buildJpeg()), whole(buildCr3({ ctmd: ctmdRecord() })));

// The seeds themselves must pass, and the two built in memory must give their count.
for (const s of seeds) await run('seed', s);
{
  const j = await readShutterCount(fileLike(whole(buildJpeg())));
  const c = await readShutterCount(fileLike(whole(buildCr3({ ctmd: ctmdRecord() }))));
  if (j.shutterCount !== 12345 || c.shutterCount !== 54321) {
    console.error(`built-in seeds misread: JPEG ${j.shutterCount} (${j.reason}), CR3 ${c.shutterCount} (${c.reason})`);
    process.exit(1);
  }
}

const hostile = Object.keys(HOSTILE);
for (let i = 0; i < CASES; i++) {
  const roll = rnd();
  if (roll < 0.80) await run('mutated', mutate(pick(seeds)));
  else if (roll < 0.90) await run('random', randomFile());
  else { const k = pick(hostile); await run(`hostile:${k}`, whole(HOSTILE[k]())); }
}
// Every hostile shape at least a few times, whatever the dice said.
for (const k of hostile) for (let i = 0; i < 3; i++) await run(`hostile:${k}`, whole(HOSTILE[k]()));

console.log(`parser: ${path.relative(ROOT, PARSER_DIR) || PARSER_DIR}`);
console.log(`seeds: ${realSeeds} sample photos + 2 built in memory; random seed ${SEED}`);
console.log(`cases: ${stats.cases} (${Object.entries(stats.byKind).filter(([k]) => !k.startsWith('hostile:')).map(([k, v]) => `${k} ${v}`).join(', ')}, hostile ${Object.entries(stats.byKind).filter(([k]) => k.startsWith('hostile:')).reduce((n, [, v]) => n + v, 0)})`);
console.log(`still gave a count: ${stats.supported}; refused with a reason: ${stats.cases - stats.supported - stats.failed}`);
console.log(`slowest case: ${stats.maxMs.toFixed(1)} ms (budget ${BUDGET_MS} ms); most parser steps: ${stats.maxSteps} (limit ${MAX_STEPS})`);
if (args.includes('--reasons')) {
  for (const [k, v] of [...stats.reasons].sort((a, b) => b[1] - a[1])) console.log(`  ${String(v).padStart(5)}  ${k}`);
}
if (stats.failed) {
  console.error(`FAILED: ${stats.failed} of ${stats.cases} cases`);
  for (const f of failures) console.error(`  #${f.n} ${f.kind} (${f.size} bytes): ${f.bad.join('; ')}`);
  process.exit(1);
}
console.log('all cases passed');
