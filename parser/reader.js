// Bounds-checked random-access window over a file.
// Only the blocks that were loaded are held in memory. A read outside them
// throws NeedMore, the caller loads that block and parses again.

export class NeedMore extends Error {
  constructor(start, end) {
    super(`need bytes ${start}-${end}`);
    this.start = start;
    this.end = end;
  }
}

// `code` (and `args`) name the refusal so the page can show it in another
// language; `message` stays the English text.
export class ParseError extends Error {
  constructor(message, code = null, args = null) {
    super(message);
    this.code = code;
    this.args = args;
  }
}

// Most bounds-checked reads allowed for one file, over all parse passes. Every
// loop in the parser reads through Buf, so this bounds the work a crafted file
// can cause. A real photo needs about a thousand.
export const MAX_STEPS = 400000;

export class Buf {
  /** @param {number} total file size in bytes */
  constructor(total) {
    this.total = total;
    this.chunks = [];   // { start, end, u8, view }
    this.loaded = 0;
    this.steps = 0;
  }

  /** Add the bytes of [start, start + u8.length). */
  add(start, u8) {
    this.chunks.push({
      start, end: start + u8.length, u8,
      view: new DataView(u8.buffer, u8.byteOffset, u8.byteLength),
    });
    this.loaded += u8.length;
  }

  /** The chunk holding [off, off + n), or throw. */
  chunk(off, n) {
    if (++this.steps > MAX_STEPS) {
      throw new ParseError('The metadata in this file is too complex to read safely, so it was not read.', 'too-complex');
    }
    const end = off + n;
    if (!Number.isSafeInteger(off) || !Number.isSafeInteger(n) || off < 0 || n < 0 || end > this.total) {
      throw new ParseError('The file is damaged or incomplete (a pointer leads outside the file).', 'bad-pointer');
    }
    for (const c of this.chunks) {
      if (off >= c.start && end <= c.end) return c;
    }
    throw new NeedMore(off, end);
  }

  u8at(off) { const c = this.chunk(off, 1); return c.u8[off - c.start]; }
  u16(off, le) { const c = this.chunk(off, 2); return c.view.getUint16(off - c.start, le); }
  i16(off, le) { const c = this.chunk(off, 2); return c.view.getInt16(off - c.start, le); }
  u32(off, le) { const c = this.chunk(off, 4); return c.view.getUint32(off - c.start, le); }
  u64(off, le) {
    const a = this.u32(off, le), b = this.u32(off + 4, le);
    return le ? b * 4294967296 + a : a * 4294967296 + b;
  }
  bytes(off, n) { const c = this.chunk(off, n); return c.u8.subarray(off - c.start, off - c.start + n); }

  /** Latin-1 text of n bytes, without checking for a terminator. */
  ascii(off, n) {
    const b = this.bytes(off, n);
    let s = '';
    for (let i = 0; i < b.length; i++) s += String.fromCharCode(b[i]);
    return s;
  }
}
