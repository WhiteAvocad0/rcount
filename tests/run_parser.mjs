#!/usr/bin/env node
// Run the JS parser over sample photos and compare with ExifTool.
//
//   node tests/run_parser.mjs [--samples research/samples.json]
//
// Expected values come from the `exiftool_shuttercount` field of each entry in
// the samples list (default research/samples.json; not committed, like the
// photos themselves). Paths in the list resolve against the list's folder,
// its parent, this repository and samples/. Without a list, every photo under
// samples/ is compared with the reference parser tools/extract_count.py
// instead (which was itself validated against ExifTool 13.64). With neither,
// the test says so and exits 0.
// Sample files are only read as bytes; nothing in them is executed.

import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { readShutterCount } from '../parser/index.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const EXTS = /\.(cr3|jpe?g)$/i;
const argv = process.argv.slice(2);
const samplesJson = argv[0] === '--samples' && argv[1]
  ? path.resolve(argv[1]) : path.join(ROOT, 'research', 'samples.json');

// Many samples are only the first 2 MiB of a photo ("head2M_*"). A CR3 keeps
// its count in a small block near the end, which the sample agent saves next
// to the head as "<sample>.ctmd" and describes in ctmd_ranges.json beside the
// samples list (see tools/validate.py --ranges).
const pieces = new Map();
const rangesJson = path.join(path.dirname(samplesJson), 'ctmd_ranges.json');
if (fs.existsSync(rangesJson)) {
  for (const r of JSON.parse(fs.readFileSync(rangesJson, 'utf8'))) {
    if (r && typeof r.sample === 'string') pieces.set(path.resolve(r.sample), r);
  }
}

function readAt(p, start, n) {
  const b = Buffer.alloc(n);
  const fd = fs.openSync(p, 'r');
  try { fs.readSync(fd, b, 0, n, start); } finally { fs.closeSync(fd); }
  return b;
}

// File-like object with the same slice().arrayBuffer() the browser gives the
// parser. It reads only the requested range from disk and counts the bytes.
// A head-only sample with its .ctmd piece behaves like the full-size photo;
// asking for bytes that were never downloaded is an error.
function fileLike(p) {
  const headSize = fs.statSync(p).size;
  const piece = pieces.get(p);
  const piecePath = piece && (piece.save_as || `${p}.ctmd`);
  const sparse = Boolean(piece && fs.existsSync(piecePath) && fs.statSync(piecePath).size === piece.size);
  const f = { size: sparse ? piece.full_size : headSize, bytesFromDisk: 0, sparse };
  f.slice = (start, end) => ({
    async arrayBuffer() {
      end = Math.min(end, f.size);
      const n = Math.max(0, end - start);
      let b;
      if (end <= headSize) b = readAt(p, start, n);
      else if (sparse && start >= piece.offset && end <= piece.offset + piece.size) b = readAt(piecePath, start - piece.offset, n);
      else if (sparse && start >= piece.offset && start < piece.offset + piece.size) {
        // block rounded past the piece: the tail of the real file is not on disk
        b = Buffer.alloc(n);
        readAt(piecePath, start - piece.offset, piece.offset + piece.size - start).copy(b);
      } else throw new Error(`bytes ${start}-${end} of this sample were not downloaded`);
      f.bytesFromDisk += n;
      return b.buffer.slice(b.byteOffset, b.byteOffset + n);
    },
  });
  return f;
}

function resolveSample(s, base) {
  for (const c of [s, path.join(base, s), path.join(base, '..', s), path.join(ROOT, s), path.join(ROOT, 'samples', s)]) {
    if (fs.existsSync(c) && fs.statSync(c).isFile()) return path.resolve(c);
  }
  return null;
}

// Collect { file, expected } from any object that has exiftool_shuttercount
// and a string naming an existing photo.
function collect(node, base, out) {
  if (Array.isArray(node)) { for (const v of node) collect(v, base, out); return; }
  if (!node || typeof node !== 'object') return;
  if ('exiftool_shuttercount' in node) {
    for (const v of Object.values(node)) {
      if (typeof v !== 'string' || !EXTS.test(v)) continue;
      const file = resolveSample(v, base);
      if (file) {
        const e = node.exiftool_shuttercount;
        out.push({ file, expected: e === null || e === '' ? null : Number(e), hasExpected: true });
        return;
      }
    }
    return;
  }
  for (const v of Object.values(node)) collect(v, base, out);
}

function scan(dir, out) {
  if (!fs.existsSync(dir)) return;
  for (const d of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, d.name);
    if (d.isDirectory()) scan(p, out);
    else if (EXTS.test(d.name)) out.push({ file: p, expected: null, hasExpected: false });
  }
}

const cases = [];
let compared = fs.existsSync(samplesJson);
if (compared) collect(JSON.parse(fs.readFileSync(samplesJson, 'utf8')), path.dirname(samplesJson), cases);
else scan(path.join(ROOT, 'samples'), cases);

let expectedFrom = 'exiftool';
if (!compared && cases.length) {
  // Reference parser: reads the files as data only (python -I, paths as arguments).
  const py = spawnSync('python3', ['-I', path.join(ROOT, 'tools', 'extract_count.py'), ...cases.map((c) => c.file)],
    { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  const byFile = new Map();
  for (const l of (py.stdout || '').split('\n')) {
    if (!l.trim()) continue;
    try { const r = JSON.parse(l); byFile.set(path.resolve(r.file), r); } catch { /* not a result line */ }
  }
  if (byFile.size) {
    expectedFrom = 'reference';
    for (const c of cases) {
      const r = byFile.get(c.file);
      if (r) { c.expected = r.shutter_count ?? null; c.hasExpected = true; }
    }
    console.log(`${samplesJson} not found: comparing with tools/extract_count.py\n`);
  } else {
    console.log(`${samplesJson} not found and the reference parser gave no output: nothing is compared\n`);
  }
}

if (cases.length === 0) {
  console.log(compared
    ? `SKIPPED: none of the photos listed in ${samplesJson} exist on disk`
    : `SKIPPED: no samples list at ${samplesJson} and no photos under samples/.\n`
      + 'Sample photos are not part of this repository. Put CR3/JPEG files under samples/ (git-ignored)\n'
      + 'or pass --samples LIST.json; see README.md, "Tests".');
  process.exit(0);
}

const rows = [];
let mismatches = 0;
for (const c of cases.sort((a, b) => a.file.localeCompare(b.file))) {
  let res, status;
  const f = fileLike(c.file);
  try {
    res = await readShutterCount(f);
    if (!c.hasExpected) status = 'n/a';
    else if (res.shutterCount === c.expected) status = res.shutterCount === null ? 'both-none' : 'ok';
    else if (res.shutterCount === null && /incomplete/.test(res.reason || '')) status = 'head-only';
    else status = 'MISMATCH';
  } catch (e) {
    res = { reason: `${e.name}: ${e.message}` };
    status = 'ERROR';
  }
  if (status === 'MISMATCH' || status === 'ERROR') mismatches++;
  rows.push({
    status,
    model: res.model ?? '-',
    fw: res.firmware ?? '-',
    parser: res.shutterCount ?? '-',
    expected: c.hasExpected ? (c.expected ?? '-') : '?',
    mode: res.shutterMode ?? '-',
    read: f.bytesFromDisk,
    reads: (res.reads || []).map(([a, b]) => `${a}+${b - a}`).join(' ') || '-',
    file: path.relative(ROOT, c.file),
    note: res.supported ? '' : (res.reason ?? ''),
  });
}

const cols = ['status', 'model', 'fw', 'parser', 'expected', 'mode', 'read', 'reads', 'file'];
const width = Object.fromEntries(cols.map((k) => [k, Math.max(k.length, ...rows.map((r) => String(r[k]).length))]));
const line = (r) => cols.map((k) => String(r[k]).padEnd(width[k])).join('  ');
console.log(line(Object.fromEntries(cols.map((k) => [k, k]))));
for (const r of rows) console.log(line(r) + (r.note ? `\n    -> ${r.note}` : ''));

const n = (s) => rows.filter((r) => r.status === s).length;
console.log(`\nexpected = ${expectedFrom}; ${rows.length} files: ${n('ok')} ok, ${n('both-none')} both-none, ${n('n/a')} not compared, ${n('head-only')} head-only (count block not downloaded), ${n('MISMATCH')} mismatch, ${n('ERROR')} error`);
process.exit(mismatches ? 1 : 0);
