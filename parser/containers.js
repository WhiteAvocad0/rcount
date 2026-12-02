// Container walking: TIFF IFDs, JPEG segments and ISO BMFF (CR3) boxes.
// Written from the public format descriptions; contains no ExifTool code.

import { ParseError } from './reader.js';

const TYPE_SIZE = { 1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 13: 4 };

// Canon's metadata box inside moov: uuid 85c0b687-820f-11e0-8111-f4ce462b6a48
const CANON_UUID = [0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];

/** Read a TIFF header at `base`. Returns { le, ifdOffset }. */
export function tiffHeader(buf, base) {
  const mark = buf.ascii(base, 2);
  const le = mark === 'II' ? true : mark === 'MM' ? false : null;
  if (le === null || buf.u16(base + 2, le) !== 42) {
    throw new ParseError('The photo metadata is damaged (bad TIFF header).', 'bad-tiff');
  }
  return { le, ifdOffset: buf.u32(base + 4, le) };
}

/**
 * Read one IFD. Returns Map: tag -> { type, count, size, pos }, where `pos`
 * is the absolute file offset of the value.
 */
export function parseIfd(buf, base, ifdOffset, le) {
  const start = base + ifdOffset;
  const n = buf.u16(start, le);
  if (n > 1024) throw new ParseError('The photo metadata is damaged (implausible tag count).', 'bad-tag-count');
  buf.bytes(start + 2, n * 12);   // one bounds check for the whole table
  const out = new Map();
  for (let i = 0; i < n; i++) {
    const e = start + 2 + i * 12;
    const tag = buf.u16(e, le);
    const type = buf.u16(e + 2, le);
    const count = buf.u32(e + 4, le);
    const size = (TYPE_SIZE[type] || 1) * count;
    const pos = size <= 4 ? e + 8 : base + buf.u32(e + 8, le);
    if (!out.has(tag)) out.set(tag, { type, count, size, pos });
  }
  return out;
}

// Longest metadata string read. Canon's model, firmware and date strings are
// far shorter; a crafted entry can claim gigabytes.
export const MAX_STRING = 128;

/**
 * String value of an IFD entry: at most MAX_STRING bytes, up to the first NUL,
 * printable ASCII only (no control, bidi or other display-altering characters
 * reach the page), trimmed.
 */
export function ifdString(buf, entry) {
  const s = buf.ascii(entry.pos, Math.min(entry.size, MAX_STRING));
  const nul = s.indexOf('\0');
  return (nul < 0 ? s : s.slice(0, nul)).replace(/[^\x20-\x7e]/g, '').trim();
}

/** Iterate ISO BMFF boxes in [start, end): yields { type, start, end }. */
export function* boxes(buf, start, end) {
  let pos = start;
  while (pos + 8 <= end) {
    let size = buf.u32(pos, false);
    const type = buf.ascii(pos + 4, 4);
    let header = 8;
    if (size === 1) {
      size = buf.u64(pos + 8, false);
      header = 16;
    } else if (size === 0) {
      size = end - pos;
    }
    if (size < header) throw new ParseError('The file is damaged (bad box size).', 'bad-box');
    // A box never extends past its parent (a cut-off file ends inside mdat).
    const boxEnd = Math.min(pos + size, end);
    yield { type, start: pos + header, end: boxEnd };
    pos = boxEnd;
  }
}

function firstBox(buf, start, end, type) {
  for (const b of boxes(buf, start, end)) if (b.type === type) return b;
  return null;
}

/** If this trak is Canon's CTMD metadata track, return its first sample { offset, size }. */
function ctmdSample(buf, trak) {
  let box = trak;
  for (const type of ['mdia', 'minf', 'stbl']) {
    box = firstBox(buf, box.start, box.end, type);
    if (!box) return null;
  }
  const stsd = firstBox(buf, box.start, box.end, 'stsd');
  if (!stsd || buf.ascii(stsd.start + 12, 4) !== 'CTMD') return null;
  const stsz = firstBox(buf, box.start, box.end, 'stsz');
  const co64 = firstBox(buf, box.start, box.end, 'co64');
  const stco = co64 ? null : firstBox(buf, box.start, box.end, 'stco');
  const co = co64 || stco;
  if (!stsz || !co) return null;
  let size = buf.u32(stsz.start + 4, false);
  const count = buf.u32(stsz.start + 8, false);
  if (size === 0 && count) size = buf.u32(stsz.start + 12, false);
  if (!buf.u32(co.start + 4, false) || !size) return null;
  const offset = co64 ? buf.u64(co.start + 8, false) : buf.u32(co.start + 8, false);
  return { offset, size };
}

/**
 * Find the metadata of a CR3 file. Returns absolute offsets
 * { cmt1, cmt2, cmt3 } (IFD0, ExifIFD, static Canon MakerNotes) and
 * ctmd: { offset, size } of the first CTMD sample, or null.
 */
export function locateCr3(buf) {
  const moov = firstBox(buf, 0, buf.total, 'moov');
  if (!moov) throw new ParseError('This CR3 file has no metadata (no moov box).', 'cr3-no-metadata');
  const found = {};
  let ctmd = null;
  for (const box of boxes(buf, moov.start, moov.end)) {
    if (box.type === 'uuid') {
      const id = buf.bytes(box.start, 16);
      if (!CANON_UUID.every((b, i) => id[i] === b)) continue;
      for (const c of boxes(buf, box.start + 16, box.end)) {
        if (!(c.type in found)) found[c.type] = c.start;
      }
    } else if (box.type === 'trak' && !ctmd) {
      ctmd = ctmdSample(buf, box);
    }
  }
  if (found.CMT3 === undefined) throw new ParseError('This CR3 file has no Canon maker notes.', 'cr3-no-makernotes');
  return { cmt1: found.CMT1, cmt2: found.CMT2, cmt3: found.CMT3, ctmd };
}

// Most MakerNotes blocks taken from one CTMD sample (a real one holds one to
// three). Without a cap, a crafted sample of tiny blocks that share one large
// IFD costs gigabytes of memory.
export const MAX_CTMD_NOTES = 16;

/**
 * MakerNotes IFDs inside a CTMD sample, as [{ le, ifd }].
 * The sample is a run of little-endian records: u32 size, u16 type, 6 more
 * header bytes, data. Record types 7, 8 and 9 hold blocks of u32 size,
 * u32 tag; the block with tag 0x927c is a TIFF header plus a MakerNotes IFD.
 */
export function ctmdMakerNotes(buf, offset, size) {
  const out = [];
  const end = offset + size;
  let pos = offset;
  while (pos + 12 <= end) {
    const rsize = buf.u32(pos, true);
    const rtype = buf.u16(pos + 4, true);
    if (rsize < 12 || pos + rsize > end) break;
    if (rtype >= 7 && rtype <= 9) {
      const rend = pos + rsize;
      let p = pos + 12;
      while (p + 8 < rend) {
        const blen = buf.u32(p, true);
        if (blen < 8 || p + blen > rend) break;
        if (buf.u32(p + 4, true) === 0x927c && blen >= 16) {
          const h = tiffHeader(buf, p + 8);
          out.push({ le: h.le, ifd: parseIfd(buf, p + 8, h.ifdOffset, h.le) });
          if (out.length >= MAX_CTMD_NOTES) return out;
        }
        p += blen;
      }
    }
    pos += rsize;
  }
  return out;
}

/** Find the TIFF header of the Exif APP1 segment in a JPEG. */
export function locateJpegTiff(buf) {
  let pos = 2;
  for (;;) {
    if (pos + 4 > buf.total || buf.u8at(pos) !== 0xff) return null;
    const marker = buf.u8at(pos + 1);
    if (marker === 0xff) { pos += 1; continue; }      // fill byte
    if (marker === 0xda || marker === 0xd9) return null; // image data: no Exif before it
    const size = buf.u16(pos + 2, false);
    if (size < 2) return null;
    if (marker === 0xe1 && size >= 8 && buf.ascii(pos + 4, 6) === 'Exif\0\0') return pos + 10;
    pos += 2 + size;
  }
}
