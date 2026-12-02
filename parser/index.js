// Canon shutter-count reader. Runs in the browser and in Node.
//
//   CR3:  moov -> Canon uuid -> CMT1 (IFD0), CMT2 (ExifIFD), CMT3 (static
//         MakerNotes: firmware, FileInfo). CameraInfo is not in CMT3: it is in
//         the CTMD metadata track, whose one sample sits in mdat, usually near
//         the END of the file. So a CR3 needs two small reads: head and CTMD.
//   JPEG: APP1 Exif -> IFD0 -> ExifIFD -> MakerNote (tag 0x927c)
//   then MakerNotes tag 0x000d (CameraInfo) -> ShutterCount at a per-model offset.
//
// Ported from tools/extract_count.py. Offsets: see models.js.

import { Buf, NeedMore, ParseError } from './reader.js';
import { tiffHeader, parseIfd, ifdString, locateCr3, ctmdMakerNotes, locateJpegTiff } from './containers.js';
import { TABLES, NO_COUNT } from './models.js';

export const INITIAL_BYTES = 128 * 1024;       // first read: the head (CR3 moov ends by ~41 KB; JPEG Exif is in the first 64 KiB)
export const BLOCK_BYTES = 64 * 1024;          // smallest later read
export const MAX_BLOCK = 16 * 1024 * 1024;     // largest single read
export const MAX_TOTAL = 32 * 1024 * 1024;     // most bytes ever held for one file
export const MAX_READS = 16;

const SENTINELS = [0, 65535, 0xffffffff];
const SHUTTER_MODES = { 0: 'Mechanical', 1: 'Electronic first curtain', 2: 'Electronic' };

function emptyResult() {
  return {
    fileType: null, make: null, model: null, firmware: null,
    shutterCount: null, dateTimeOriginal: null, shutterMode: null,
    counts: null, countsCode: null, confidence: null, supported: false,
    // reasonCode / reasonArgs identify `reason` for translation by a caller.
    reason: null, reasonCode: null, reasonArgs: null,
  };
}

function fwParts(s) { return s.split('.').map(Number); }
function fwAtLeast(fw, min) {
  const a = fwParts(fw), b = fwParts(min);
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const d = (a[i] || 0) - (b[i] || 0);
    if (d !== 0) return d > 0;
  }
  return true;
}

function tagApplies(tag, fileType, fw) {
  if (tag.fileType && tag.fileType !== fileType) return false;
  if (tag.fwEq && fw !== tag.fwEq) return false;
  if (tag.fwGe && (!fw || !fwAtLeast(fw, tag.fwGe))) return false;
  return true;
}

// "2024:05:17 09:30:12" -> "2024-05-17 09:30:12"
function exifDate(s) {
  const m = /^(\d{4}):(\d{2}):(\d{2}) (\d{2}:\d{2}:\d{2})/.exec(s);
  return m && m[1] !== '0000' ? `${m[1]}-${m[2]}-${m[3]} ${m[4]}` : null;
}

/** Fill `res` from the bytes in `buf`. Throws NeedMore or ParseError. */
function parse(buf, res) {
  const notes = [];   // MakerNotes IFDs in priority order: { le, ifd }
  let ifd0 = null, exif = null, truncated = false;

  if (buf.total >= 12 && buf.ascii(4, 4) === 'ftyp') {
    if (buf.ascii(8, 4) !== 'crx ') {
      throw new ParseError('This is not a Canon CR3 file. Only Canon CR3 and JPEG photos are supported.', 'not-cr3');
    }
    res.fileType = 'CR3';
    const { cmt1, cmt2, cmt3, ctmd } = locateCr3(buf);
    if (cmt1 !== undefined) {
      const h = tiffHeader(buf, cmt1);
      ifd0 = parseIfd(buf, cmt1, h.ifdOffset, h.le);
    }
    if (cmt2 !== undefined) {
      const h = tiffHeader(buf, cmt2);
      exif = parseIfd(buf, cmt2, h.ifdOffset, h.le);
    }
    readBasics(buf, res, ifd0, exif);
    const h = tiffHeader(buf, cmt3);
    notes.push({ le: h.le, ifd: parseIfd(buf, cmt3, h.ifdOffset, h.le) });
    if (ctmd) {
      if (ctmd.offset + ctmd.size > buf.total) truncated = true;
      else {
        if (ctmd.size <= MAX_BLOCK) buf.bytes(ctmd.offset, ctmd.size);  // fetch the sample in one read
        notes.push(...ctmdMakerNotes(buf, ctmd.offset, ctmd.size));
      }
    }
  } else if (buf.total >= 4 && buf.u8at(0) === 0xff && buf.u8at(1) === 0xd8) {
    res.fileType = 'JPEG';
    const base = locateJpegTiff(buf);
    if (base === null) {
      throw new ParseError('This JPEG has no camera metadata. Edited, exported or shared copies usually lose it; use the original file from the camera.', 'jpeg-no-metadata');
    }
    const h = tiffHeader(buf, base);
    const le = h.le;
    ifd0 = parseIfd(buf, base, h.ifdOffset, le);
    const ptr = ifd0.get(0x8769);
    if (ptr) exif = parseIfd(buf, base, buf.u32(ptr.pos, le), le);
    readBasics(buf, res, ifd0, exif);
    const note = exif && exif.get(0x927c);
    if (res.make && !/^canon/i.test(res.make)) {
      throw new ParseError(`This photo is from a ${res.make} camera. Only Canon cameras are supported for now.`, 'not-canon', { make: res.make });
    }
    if (!note) {
      throw new ParseError('This JPEG has no Canon maker notes. Edited, exported or shared copies usually lose them; use the original file from the camera.', 'jpeg-no-makernotes');
    }
    // Canon MakerNote: a bare IFD whose offsets are relative to the TIFF header.
    notes.push({ le, ifd: parseIfd(buf, base, note.pos - base, le) });
  } else {
    throw new ParseError('This file type is not supported. Choose a Canon CR3 or an original JPEG from the camera.', 'bad-file-type');
  }

  if (res.make && !/^canon/i.test(res.make)) {
    throw new ParseError(`This photo is from a ${res.make} camera. Only Canon cameras are supported for now.`, 'not-canon', { make: res.make });
  }

  const find = (tag) => {
    for (const n of notes) if (n.ifd.has(tag)) return { le: n.le, entry: n.ifd.get(tag) };
    return null;
  };

  const fw = find(0x07);
  if (fw) {
    const m = /(\d+\.\d+\.\d+)/.exec(ifdString(buf, fw.entry));
    res.firmware = m ? m[1] : null;
  }

  const fileInfo = find(0x93);              // FileInfo: int16 array
  if (fileInfo && fileInfo.entry.size >= 48) {
    const v = buf.i16(fileInfo.entry.pos + 46, fileInfo.le);  // index 23 = ShutterMode
    res.shutterMode = SHUTTER_MODES[v] || null;
  }

  const model = res.model || '';
  const table = TABLES.find((t) => t.model.test(model));
  if (!table) {
    const known = NO_COUNT.find((n) => n.model.test(model));
    res.reason = known
      ? known.reason
      : `${model || 'This camera'} is not on the supported list: no shutter count is documented for its files, so none is shown.`;
    res.reasonCode = known ? known.code : (model ? 'unlisted-model' : 'unlisted-unknown');
    res.reasonArgs = known || !model ? null : { model };
    return;
  }

  const hit = find(0x0d);
  if (!hit) {
    res.reason = truncated
      ? 'This file is incomplete: the part that holds the count is missing. Use the complete original file.'
      : 'This file has no CameraInfo record, which is where the count is kept.';
    res.reasonCode = truncated ? 'incomplete' : 'no-camerainfo';
    return;
  }
  const info = hit.entry, le = hit.le;
  if (table.count !== undefined && info.count !== table.count) {
    res.reason = 'The camera data in this file has an unexpected layout (perhaps newer firmware), so no count is shown.';
    res.reasonCode = 'unexpected-layout';
    return;
  }
  if (table.prefix) {
    const p = buf.bytes(info.pos, table.prefix.length);
    if (!table.prefix.every((b, i) => p[i] === b)) {
      res.reason = 'The camera data in this file has an unexpected layout (perhaps newer firmware), so no count is shown.';
      res.reasonCode = 'unexpected-layout';
      return;
    }
  }

  let sawSentinel = false;
  for (const tag of table.tags) {
    if (!tagApplies(tag, res.fileType, res.firmware)) continue;
    if (tag.offset + 4 > info.size) continue;
    const v = buf.u32(info.pos + tag.offset, le);
    if (tag.rejectSentinels && SENTINELS.includes(v)) { sawSentinel = true; continue; }
    res.shutterCount = v;
    res.counts = table.counts;
    res.countsCode = table.countsCode;
    res.confidence = table.confidence;
    res.supported = true;
    return;
  }
  res.reason = sawSentinel
    ? 'This file holds no count. Images assembled in camera (such as panoramas) do not record one; try an ordinary photo.'
    : `No count location is confirmed for this camera with firmware ${res.firmware || 'unknown'} (${res.fileType} file), so none is shown.`;
  res.reasonCode = sawSentinel ? 'composite' : 'no-location';
  res.reasonArgs = sawSentinel ? null : { firmware: res.firmware || 'unknown', fileType: res.fileType };
}

function readBasics(buf, res, ifd0, exif) {
  if (ifd0) {
    if (ifd0.has(0x10f)) res.make = ifdString(buf, ifd0.get(0x10f));
    if (ifd0.has(0x110)) res.model = ifdString(buf, ifd0.get(0x110));
  }
  if (exif && exif.has(0x9003)) res.dateTimeOriginal = exifDate(ifdString(buf, exif.get(0x9003)));
}

/**
 * Read the shutter count from a File/Blob. The file is never read whole:
 * the first INITIAL_BYTES are read, then only the blocks that metadata
 * pointers lead to (for a CR3, one block near the end of the file).
 * Never throws for unsupported or damaged files; see `supported` and `reason`.
 */
export async function readShutterCount(file) {
  const buf = new Buf(file.size);
  const load = async (start, end) => {
    buf.add(start, new Uint8Array(await file.slice(start, end).arrayBuffer()));
  };
  await load(0, Math.min(INITIAL_BYTES, file.size));

  let res;
  for (let reads = 1; ; reads++) {
    res = emptyResult();
    try {
      parse(buf, res);
    } catch (e) {
      if (e instanceof NeedMore) {
        const start = e.start;
        const end = Math.min(file.size, Math.max(e.end, start + BLOCK_BYTES));
        if (reads < MAX_READS && end - start <= MAX_BLOCK && buf.loaded + (end - start) <= MAX_TOTAL) {
          await load(start, end);
          continue;
        }
        res.reason = 'The metadata in this file is not laid out as expected, so it was not read.';
        res.reasonCode = 'unexpected-metadata';
        res.reasonArgs = null;
      } else if (e instanceof ParseError) {
        res.reason = e.message;
        res.reasonCode = e.code;
        res.reasonArgs = e.args;
      } else {
        throw e;
      }
      res.supported = false;
      res.shutterCount = null;
    }
    break;
  }
  res.bytesRead = buf.loaded;
  res.reads = buf.chunks.map((c) => [c.start, c.end]);
  res.fileSize = file.size;
  return res;
}
