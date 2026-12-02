#!/usr/bin/env python3
"""Reference Canon shutter-count reader (stdlib only, no ExifTool).

Path: CR3 (ISO BMFF) -> moov -> Canon uuid -> CMT1 (Model) + CMT3 (static
Canon MakerNotes).  CMT3 has no CameraInfo, so the reader follows the CTMD
metadata track (moov/trak, sample entry 'CTMD') to its sample in mdat, whose
type 7/8/9 records carry a second MakerNotes IFD with tag 0x000d CameraInfo.
JPEG (APP1 Exif) and TIFF/CR2 go IFD0 -> ExifIFD -> MakerNote 0x927c.

The offsets in TABLES are facts documented by ExifTool (Phil Harvey,
https://exiftool.org, lib/Image/ExifTool/Canon.pm v5.09 in ExifTool 13.64)
and its cited contributors.  This file is an independent implementation and
contains no ExifTool code.  See research/canon-shuttercount-map.md.

Usage:
  python3 -I extract_count.py FILE [FILE...]     one JSON object per line
  python3 -I extract_count.py --dump-map         machine-readable map (JSON)
"""
import json
import re
import struct
import sys

SOURCE = "ExifTool 13.64 lib/Image/ExifTool/Canon.pm v5.09 (git 3d7a0538)"
CANON_UUID = bytes.fromhex("85c0b687820f11e08111f4ce462b6a48")
MAX_READ = 16 * 1024 * 1024      # largest single block we will read
SENTINELS = (0, 65535, 0xFFFFFFFF)

ALL = "electronic + mechanical shutter"
NO_MECH = "electronic + EFCS (body has no fully mechanical shutter)"


def T(name, off, fmt="int32u", add=0, meaning=None, conf="high", line=None,
      **cond):
    """One CameraInfo tag.  cond: filetype, fw_eq, fw_ge, model, reject."""
    return dict(name=name, offset=off, format=fmt, add=add, meaning=meaning,
                confidence=conf, source_line=line, **cond)


def idx(file_off, dir_off, line, file_fmt="int32u", dir_add=-1, **cond):
    return [T("FileIndex", file_off, file_fmt, 1, line=line, **cond),
            T("DirectoryIndex", dir_off, "int32u", dir_add, line=line, **cond)]


# CameraInfo tables in ExifTool's selection order (first match wins).
# model: regex searched in the EXIF Model string.  count: required value count
# of tag 0x000d.  prefix: required leading bytes of the record.
# models: (name, CanonModelID) pairs for documentation only.
TABLES = [
    dict(table="CameraInfo1D", model=r"\b1DS?$", tags=[],
         models=[("EOS-1D", 0x80000001), ("EOS-1DS", 0x80000167)]),
    dict(table="CameraInfo1DmkII", model=r"\b1Ds? Mark II$", tags=[],
         models=[("EOS-1D Mark II", 0x80000174), ("EOS-1Ds Mark II", 0x80000188)]),
    dict(table="CameraInfo1DmkIIN", model=r"\b1Ds? Mark II N$", tags=[],
         models=[("EOS-1D Mark II N", 0x80000232)]),
    dict(table="CameraInfo1DmkIII", model=r"\b1Ds? Mark III$",
         models=[("EOS-1D Mark III", 0x80000169), ("EOS-1Ds Mark III", 0x80000215)],
         tags=[T("ShutterCount", 0x176, add=1, conf="low", line=3615,
                 meaning="mechanical actuations; ExifTool: may be valid only "
                         "for some 1DmkIII copies, even on the same firmware")]
         + idx(0x172, 0x17E, 3608)),
    dict(table="CameraInfo1DmkIV", model=r"\b1D Mark IV$",
         models=[("EOS-1D Mark IV", 0x80000281)], tags=idx(0x22C, 0x238, 3764)),
    dict(table="CameraInfo1DX", model=r"EOS-1D X$",
         models=[("EOS-1D X", 0x80000269)], tags=idx(0x2D0, 0x2DC, 3868)),
    dict(table="CameraInfo5D", model=r"EOS 5D$",
         models=[("EOS 5D", 0x80000213)],
         tags=idx(0xD0, 0xCC, 3983, file_fmt="int16u", dir_add=0)),
    dict(table="CameraInfo5DmkII", model=r"EOS 5D Mark II$",
         models=[("EOS 5D Mark II", 0x80000218)], tags=idx(0x1BB, 0x1C7, 4369)),
    dict(table="CameraInfo5DmkIII", model=r"EOS 5D Mark III$",
         models=[("EOS 5D Mark III", 0x80000285)], tags=idx(0x28C, 0x298, 4516)),
    dict(table="CameraInfo6D", model=r"EOS 6D$",
         models=[("EOS 6D", 0x80000302)], tags=idx(0x2AA, 0x2B6, 4620)),
    dict(table="CameraInfo7D", model=r"EOS 7D$",
         models=[("EOS 7D", 0x80000250)], tags=idx(0x1EB, 0x1F7, 4776)),
    dict(table="CameraInfo40D", model=r"EOS 40D$",
         models=[("EOS 40D", 0x80000190)], tags=idx(0x133, 0x13F, 4884)),
    dict(table="CameraInfo50D", model=r"EOS 50D$",
         models=[("EOS 50D", 0x80000261)], tags=idx(0x19B, 0x1A7, 5024)),
    dict(table="CameraInfo60D", model=r"EOS 60D$",
         models=[("EOS 60D", 0x80000287)], tags=idx(0x1D9, 0x1E5, 5121)),
    dict(table="CameraInfo70D", model=r"EOS 70D$",
         models=[("EOS 70D", 0x80000325)], tags=idx(0x2B3, 0x2BF, 5742)),
    dict(table="CameraInfo80D", model=r"EOS 80D$",
         models=[("EOS 80D", 0x80000350)], tags=idx(0x4AE, 0x4BA, 5823)),
    dict(table="CameraInfo450D", model=r"\b(450D|REBEL XSi|Kiss X2)\b",
         models=[("EOS 450D / Rebel XSi / Kiss X2", 0x80000176)],
         tags=idx(0x13F, 0x133, 5916, dir_add=0)),
    dict(table="CameraInfo500D", model=r"\b(500D|REBEL T1i|Kiss X3)\b",
         models=[("EOS 500D / Rebel T1i / Kiss X3", 0x80000252)],
         tags=idx(0x1D3, 0x1DF, 6041)),
    dict(table="CameraInfo550D", model=r"\b(550D|REBEL T2i|Kiss X4)\b",
         models=[("EOS 550D / Rebel T2i / Kiss X4", 0x80000270)],
         tags=idx(0x1E4, 0x1F0, 6146)),
    dict(table="CameraInfo600D", model=r"\b(600D|REBEL T3i|Kiss X5)\b",
         models=[("EOS 600D / Rebel T3i / Kiss X5", 0x80000286)],
         tags=idx(0x1DB, 0x1E7, 6251)),
    dict(table="CameraInfo650D", model=r"\b(650D|REBEL T4i|Kiss X6i)\b",
         models=[("EOS 650D / Rebel T4i / Kiss X6i", 0x80000301)],
         tags=idx(0x270, 0x27C, 6353)),
    dict(table="CameraInfo650D", model=r"\b(700D|REBEL T5i|Kiss X7i)\b",
         models=[("EOS 700D / Rebel T5i / Kiss X7i", 0x80000326)],
         tags=idx(0x274, 0x280, 6362)),
    dict(table="CameraInfo750D", model=r"\b(750D|Rebel T6i|Kiss X8i)\b",
         models=[("EOS 750D / Rebel T6i / Kiss X8i", 0x80000393)], tags=[]),
    dict(table="CameraInfo750D", model=r"\b(760D|Rebel T6s|8000D)\b",
         models=[("EOS 760D / Rebel T6s / 8000D", 0x80000347)], tags=[]),
    dict(table="CameraInfo1000D", model=r"\b(1000D|REBEL XS|Kiss F)\b",
         models=[("EOS 1000D / Rebel XS / Kiss F", 0x80000254)],
         tags=idx(0x143, 0x137, 6547, dir_add=0)),
    dict(table="CameraInfo600D", model=r"\b(1100D|REBEL T3|Kiss X50)\b",
         models=[("EOS 1100D / Rebel T3 / Kiss X50", 0x80000288)],
         tags=idx(0x1DB, 0x1E7, 6251)),
    dict(table="CameraInfo60D", model=r"\b(1200D|REBEL T5|Kiss X70)\b",
         models=[("EOS 1200D / Rebel T5 / Kiss X70", 0x80000327)], tags=[]),
    dict(table="CameraInfoR3", model=r"\bEOS R3$", count=4608, prefix="bbcc", models=[("EOS R3", 0x80000450)],
         tags=[T("ShutterCount", 0x0FA9, meaning=ALL + "; not compared with the "
                 "number shown by the camera", conf="medium", line=5631,
                 reject=SENTINELS)]),
    dict(table="CameraInfoR5m2", model=r"\bEOS (R1|R5m2)$",
         models=[("EOS R1", 0x80000495), ("EOS R5 Mark II", 0x80000496)],
         tags=[T("PowerOnFileNumber", 0x0865, "int16u", line=5307,
                 meaning="file number at power-on; not a shutter count")]),
    dict(table="CameraInfoR6", model=r"\bEOS R[56]$",
         models=[("EOS R5", 0x80000421), ("EOS R6", 0x80000453)],
         tags=[T("ShutterCount", 0x0AF1, meaning=ALL, line=5184)]),
    dict(table="CameraInfoR6m2", model=r"\bEOS (R6m2|R8|R50)$",
         models=[("EOS R6 Mark II", 0x80000481), ("EOS R8", 0x80000487),
                 ("EOS R50", 0x80000480)],
         tags=[T("ShutterCount", 0x0D29, line=5218, meaning=ALL + "; R8 and "
                 "R50 have no fully mechanical shutter, so electronic + EFCS")]),
    dict(table="CameraInfoR6m3", model=r"\bEOS R(6 Mark III|6 V|8 Mark II)$", models=[("EOS R6 Mark III", 0x80000518), ("EOS R6 V", None),
                            ("EOS R8 Mark II", 0x80000543)],
         tags=[T("ImageCount", 0x086D, "int16u", line=5518, conf="low",
                 meaning="images since the card was formatted (resets); not a "
                         "shutter count")]),
    dict(table="CameraInfoR7", model=r"\bEOS R(7|10)$", count=4608,
         prefix="bbcc",
         models=[("EOS R7", 0x80000464), ("EOS R10", 0x80000465)],
         tags=[T("ShutterCount", 0x0C93, line=5584, conf="medium",
                 reject=SENTINELS, meaning=ALL + "; composites (panorama JPEG) "
                 "store 0/65535; upper 16 bits never seen non-zero")]),
    dict(table="CameraInfoR50V", model=r"\bEOS R50 V$", tags=[],
         models=[("EOS R50 V", 0x80000516)]),
    dict(table="CameraInfoR100", model=r"\bEOS R100$", count=4608,
         prefix="bbbb", models=[("EOS R100", 0x80000498)],
         tags=[T("ShutterCount", 0x0ACF, line=5606, conf="medium",
                 reject=SENTINELS, meaning=NO_MECH)]),
    dict(table="CameraInfoRP", model=r"\bEOS RP$",
         models=[("EOS RP", 0x80000433)],
         tags=[T("ShutterCount", 0x095C, fw_eq="1.0.1", meaning=ALL, line=5551),
               T("ShutterCount", 0x0960, fw_ge="1.6.0", meaning=ALL, line=5557)]),
    dict(table="CameraInfoG5XII", model=r"\bG5 X Mark II$",
         models=[("PowerShot G5 X Mark II", 0x804)],
         tags=[T("ShutterCount", 0x0293, filetype="JPEG", meaning=ALL, line=5651),
               T("ShutterCount", 0x0A95, filetype="CR3", meaning=ALL, line=5661),
               T("DirectoryIndex", 0x0B21, filetype="JPEG", line=5667),
               T("FileIndex", 0x0B2D, add=1, filetype="JPEG", line=5673)]),
]

# Selection-condition source lines: one 5-line entry per table, in order.
assert len(TABLES) == 37
for _i, _t in enumerate(TABLES):
    _t["line"] = 1355 + 5 * _i

# Shutter counts kept in the FileInfo record (MakerNotes tag 0x0093), not in
# CameraInfo.  Index 1 of an int16 array = byte offset 2.
FILEINFO = [
    dict(models=[("EOS-1D", 0x80000001), ("EOS-1DS", 0x80000167)],
         table="FileInfo", offset=2, format="int32u", byte_order="MM",
         select="TIFF byte order is big-endian (MM)", confidence="medium",
         meaning="mechanical actuations", source_line=7817),
    dict(models=[("EOS-1D Mark II", 0x80000174), ("EOS-1Ds Mark II", 0x80000188),
                 ("EOS-1D Mark II N", 0x80000232)],
         table="FileInfo", offset=2, format="int32u, 16-bit halves swapped",
         select=r"Model =~ \b1Ds? Mark II\b", confidence="medium",
         meaning="mechanical actuations; reported to change when a settings "
                 "file is loaded on the 1DsMkII", source_line=7822),
]

# Bodies with a known CameraInfo table or model ID but no shutter count in
# ExifTool 13.64.  Everything not listed in TABLES/FILEINFO is also uncovered.
NO_COUNT = [
    ("EOS R", 0x80000424, "no CameraInfo table"),
    ("EOS Ra", None, "no CameraInfo table"),
    ("EOS R5 C", None, "model string does not match /EOS R[56]$/"),
    ("EOS R1", 0x80000495, "CameraInfoR5m2: PowerOn*/file numbers only"),
    ("EOS R5 Mark II", 0x80000496, "CameraInfoR5m2: PowerOn*/file numbers only"),
    ("EOS R6 Mark III", 0x80000518, "CameraInfoR6m3: ImageCount only (resets on format)"),
    ("EOS R6 V", None, "CameraInfoR6m3: ImageCount only"),
    ("EOS R8 Mark II", 0x80000543, "CameraInfoR6m3: ImageCount only"),
    ("EOS R50 V", 0x80000516, "CameraInfoR50V: PowerOnTime only"),
    ("EOS RP firmware 1.1.0-1.5.0", 0x80000433, "offset untested between 1.0.1 and 1.6.0"),
    ("EOS-1D X Mark II / III, 1D C", None, "no CameraInfo table"),
    ("EOS 5D Mark IV, 5DS, 5DS R, 6D Mark II, 7D Mark II, 90D, 77D", None,
     "no CameraInfo table"),
    ("EOS xxxD/xxxxD after 760D (800D, 850D, 200D, 250D, 1300D, 2000D, 4000D)",
     None, "no CameraInfo table"),
    ("EOS 10D/20D/30D/300D/350D/400D/D30/D60", None, "FileNumber only"),
    ("EOS M series (M, M2, M3, M5, M6, M6 II, M10, M50, M50 II, M100, M200)",
     None, "no CameraInfo table"),
    ("PowerShot (except G5 X Mark II)", None, "CameraInfoPowerShot: no counter"),
]

TYPE_SIZE = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8,
             11: 4, 12: 8, 13: 4}
FMT = {"int8u": "B", "int16u": "H", "int32u": "I"}


class Buf:
    """Random-access reader that records which byte ranges were needed."""

    PAGE = 4096

    def __init__(self, f, total):
        self.f, self.total, self.used = f, total, []

    def get(self, off, n):
        if off < 0 or n < 0 or off + n > self.total:
            raise ValueError("offset %d+%d outside file (%d bytes)"
                             % (off, n, self.total))
        if n > MAX_READ:
            raise ValueError("refusing to read %d bytes" % n)
        self.used.append((off, off + n))
        self.f.seek(off)
        return self.f.read(n)

    def ranges(self):
        """Merged, page-aligned [start, end) ranges that were read."""
        out = []
        for s, e in sorted(self.used):
            s -= s % self.PAGE
            e = min(self.total, e + (-e % self.PAGE))
            if out and s <= out[-1][1]:
                out[-1][1] = max(out[-1][1], e)
            else:
                out.append([s, e])
        return out


def parse_ifd(buf, base, ifd_off, bo):
    """Return {tag: (type, count, absolute value offset)}."""
    n = struct.unpack(bo + "H", buf.get(base + ifd_off, 2))[0]
    if n > 1024:
        raise ValueError("implausible IFD entry count %d" % n)
    raw = buf.get(base + ifd_off + 2, n * 12)
    out = {}
    for i in range(n):
        tag, typ, cnt, val = struct.unpack(bo + "HHII", raw[i * 12:i * 12 + 12])
        size = TYPE_SIZE.get(typ, 1) * cnt
        pos = base + ifd_off + 2 + i * 12 + 8 if size <= 4 else base + val
        out.setdefault(tag, (typ, cnt, pos))
    return out


def tiff_header(buf, base):
    h = buf.get(base, 8)
    bo = {b"II": "<", b"MM": ">"}.get(h[:2])
    if bo is None or struct.unpack(bo + "H", h[2:4])[0] != 42:
        raise ValueError("bad TIFF header at %d" % base)
    return bo, struct.unpack(bo + "I", h[4:8])[0]


def ifd_bytes(buf, entry):
    typ, cnt, pos = entry
    return buf.get(pos, TYPE_SIZE.get(typ, 1) * cnt)


def ifd_str(buf, entry):
    return ifd_bytes(buf, entry).split(b"\0")[0].decode("latin-1").strip()


def boxes(buf, start, end):
    """Yield (type, payload start, box end) for ISO BMFF boxes."""
    pos = start
    while pos + 8 <= end:
        size, typ = struct.unpack(">I4s", buf.get(pos, 8))
        hdr = 8
        if size == 1:
            size = struct.unpack(">Q", buf.get(pos + 8, 8))[0]
            hdr = 16
        elif size == 0:
            size = end - pos
        if size < hdr:
            raise ValueError("bad box size at %d" % pos)
        yield typ, pos + hdr, pos + size
        pos += size


def first(buf, start, end, name):
    for typ, s, e in boxes(buf, start, end):
        if typ == name:
            return s, e
    return None


def ctmd_sample(buf, s, e):
    """Return (offset, size) of the first sample if this trak is CTMD."""
    for name in (b"mdia", b"minf", b"stbl"):
        hit = first(buf, s, e, name)
        if hit is None:
            return None
        s, e = hit
    stsd = first(buf, s, e, b"stsd")
    if stsd is None or buf.get(stsd[0] + 12, 4) != b"CTMD":
        return None
    stsz, co = first(buf, s, e, b"stsz"), first(buf, s, e, b"co64")
    width = ">Q"
    if co is None:
        co, width = first(buf, s, e, b"stco"), ">I"
    if stsz is None or co is None:
        return None
    size, count = struct.unpack(">II", buf.get(stsz[0] + 4, 8))
    if size == 0 and count:
        size = struct.unpack(">I", buf.get(stsz[0] + 12, 4))[0]
    n = struct.unpack(">I", buf.get(co[0] + 4, 4))[0]
    if not n or not size:
        return None
    off = struct.unpack(width, buf.get(co[0] + 8, struct.calcsize(width)))[0]
    return off, size


def locate_cr3(buf):
    """Return (CMT1 base, CMT3 base, CTMD (offset, size) or None)."""
    moov = None
    for typ, s, e in boxes(buf, 0, buf.total):
        if typ == b"moov":
            moov = (s, e)
            break
    if moov is None:
        raise ValueError("no moov box")
    cmt1 = cmt3 = ctmd = None
    for typ, s, e in boxes(buf, *moov):
        if typ == b"uuid" and buf.get(s, 16) == CANON_UUID:
            found = {t: p for t, p, _ in boxes(buf, s + 16, e)}
            cmt1, cmt3 = found.get(b"CMT1"), found.get(b"CMT3")
        elif typ == b"trak" and ctmd is None:
            ctmd = ctmd_sample(buf, s, e)
    if cmt3 is None:
        raise ValueError("no Canon uuid box with CMT3 in moov")
    return cmt1, cmt3, ctmd


def ctmd_makernotes(buf, off, size):
    """Yield (TIFF base, byte order, IFD) for MakerNotes in a CTMD sample.

    Sample = little-endian records: u32 size, u16 type, 6 header bytes, data.
    Types 7/8/9 hold blocks of u32 size, u32 tag (0x927c = MakerNotes),
    then a TIFF header + IFD.
    """
    pos, end = off, off + size
    while pos + 12 <= end:
        rsize, rtype = struct.unpack("<IH", buf.get(pos, 6))
        if rsize < 12 or pos + rsize > end:
            return
        if rtype in (7, 8, 9):
            p, rend = pos + 12, pos + rsize
            while p + 8 < rend:
                blen, btag = struct.unpack("<II", buf.get(p, 8))
                if blen < 8 or p + blen > rend:
                    break
                if btag == 0x927C:
                    bo, ifd_off = tiff_header(buf, p + 8)
                    yield p + 8, bo, parse_ifd(buf, p + 8, ifd_off, bo)
                p += blen
        pos += rsize


def locate_jpeg_tiff(buf):
    pos = 2
    while True:
        m = buf.get(pos, 4)
        if m[0] != 0xFF or m[1] in (0xDA, 0xD9):
            raise ValueError("no Exif APP1 segment")
        size = struct.unpack(">H", m[2:4])[0]
        if m[1] == 0xE1 and buf.get(pos + 4, 6) == b"Exif\0\0":
            return pos + 10
        pos += 2 + size


def select_table(model, typ, cnt, record):
    for t in TABLES:
        if not re.search(t["model"], model):
            continue
        if "count" in t and cnt != t["count"]:
            continue
        if "prefix" in t and not record.startswith(bytes.fromhex(t["prefix"])):
            continue
        return t
    return None


def fw_tuple(s):
    return tuple(int(x) for x in s.split("."))


def tag_applies(tag, filetype, fw):
    if tag.get("filetype") and tag["filetype"] != filetype:
        return False
    if tag.get("fw_eq") and fw != tag["fw_eq"]:
        return False
    # numeric compare (ExifTool compares the strings; same result below 1.10)
    if tag.get("fw_ge") and (not fw or fw_tuple(fw) < fw_tuple(tag["fw_ge"])):
        return False
    return True


def parse(buf):
    head = buf.get(0, 12)
    res = {"file_type": None, "model": None, "firmware": None, "table": None,
           "shutter_count": None, "meaning": None, "confidence": None,
           "other": {}, "note": None}
    notes = []           # MakerNotes IFDs in priority order: (byte order, IFD)
    if head[4:8] == b"ftyp" and head[8:12] == b"crx ":
        res["file_type"] = "CR3"
        cmt1, mn_base, ctmd = locate_cr3(buf)
        bo, off = tiff_header(buf, mn_base)
        notes.append((bo, parse_ifd(buf, mn_base, off, bo)))
        if cmt1 is not None:
            bo1, off1 = tiff_header(buf, cmt1)
            ifd0 = parse_ifd(buf, cmt1, off1, bo1)
            if 0x110 in ifd0:
                res["model"] = ifd_str(buf, ifd0[0x110])
        res["makernotes_offset"] = mn_base
        if ctmd:
            res["ctmd"] = {"offset": ctmd[0], "size": ctmd[1]}
            if ctmd[0] + ctmd[1] > buf.total:
                res["note"] = ("CTMD sample at %d+%d lies beyond the end of "
                               "this file (truncated?)" % ctmd)
            else:
                notes += [(b, i) for _, b, i in ctmd_makernotes(buf, *ctmd)]
    else:
        if head[:2] == b"\xff\xd8":
            res["file_type"] = "JPEG"
            base = locate_jpeg_tiff(buf)
        elif head[:4] in (b"II*\0", b"MM\0*"):
            res["file_type"] = "CR2" if head[8:10] == b"CR" else "TIFF"
            base = 0
        else:
            raise ValueError("unsupported container (not CR3/JPEG/TIFF)")
        bo, off = tiff_header(buf, base)
        ifd0 = parse_ifd(buf, base, off, bo)
        if 0x110 in ifd0:
            res["model"] = ifd_str(buf, ifd0[0x110])
        if 0x10F in ifd0 and not ifd_str(buf, ifd0[0x10F]).lower().startswith("canon"):
            raise ValueError("not a Canon file")
        if 0x8769 not in ifd0:
            raise ValueError("no ExifIFD")
        exif_off = struct.unpack(bo + "I", ifd_bytes(buf, ifd0[0x8769])[:4])[0]
        exif = parse_ifd(buf, base, exif_off, bo)
        if 0x927C not in exif:
            raise ValueError("no MakerNote")
        # Canon MakerNote: bare IFD, offsets relative to the TIFF header
        notes.append((bo, parse_ifd(buf, base, exif[0x927C][2] - base, bo)))
        res["makernotes_offset"] = exif[0x927C][2]

    def find(tag):
        for order, ifd in notes:
            if tag in ifd:
                return order, ifd[tag]
        return None

    model = res["model"] or ""
    hit = find(0x07)
    if hit:
        m = re.search(r"(\d+\.\d+\.\d+)", ifd_str(buf, hit[1]))
        res["firmware"] = m.group(1) if m else None
    hit = find(0x10)
    if hit:
        res["model_id"] = "0x%08x" % struct.unpack(
            hit[0] + "I", ifd_bytes(buf, hit[1])[:4])[0]

    hit = find(0x93)                                 # FileInfo
    if hit:
        bo, fi = hit[0], ifd_bytes(buf, hit[1])
        if len(fi) >= 6 and (bo == ">" or re.search(r"\b1Ds? Mark II\b", model)):
            v = struct.unpack(bo + "I", fi[2:6])[0]
            if bo != ">":
                v = (v >> 16) | ((v & 0xFFFF) << 16)
            res.update(table="FileInfo", shutter_count=v, confidence="medium",
                       meaning="mechanical actuations")
        if len(fi) >= 48:
            res["other"]["ShutterMode"] = struct.unpack(bo + "h", fi[46:48])[0]

    hit = find(0x0D)
    if not hit:
        res["note"] = res["note"] or "no CameraInfo (tag 0x000d)"
        return res
    bo, (typ, cnt, pos) = hit
    rec = ifd_bytes(buf, hit[1])
    res["camera_info"] = {"offset": pos, "length": len(rec), "count": cnt,
                          "prefix": rec[:2].hex()}
    table = select_table(model, typ, cnt, rec)
    if table is None:
        if res["shutter_count"] is None:
            res["note"] = "model has no known CameraInfo table"
        return res
    if res["table"] is None:
        res["table"] = table["table"]
    for tag in table["tags"]:
        if not tag_applies(tag, res["file_type"], res["firmware"]):
            continue
        size = struct.calcsize(FMT[tag["format"]])
        if tag["offset"] + size > len(rec):
            continue
        v = struct.unpack(bo + FMT[tag["format"]],
                          rec[tag["offset"]:tag["offset"] + size])[0]
        if v in tag.get("reject", ()):
            res["note"] = "%s holds sentinel %d (composite image?)" % (tag["name"], v)
            continue
        v += tag["add"]
        if tag["name"] == "ShutterCount":
            res.update(shutter_count=v, meaning=tag["meaning"], table=table["table"],
                       confidence=tag["confidence"],
                       shutter_count_offset=pos + tag["offset"])
        else:
            res["other"][tag["name"]] = v
    if res["shutter_count"] is None and not res["note"]:
        res["note"] = "no shutter count known for this model/firmware/file type"
    return res


def extract(path):
    """Parse one file, reading only the byte ranges the path needs."""
    import os
    total = os.path.getsize(path)
    with open(path, "rb") as f:
        buf = Buf(f, total)
        res = parse(buf)
    res["ranges"] = buf.ranges()
    res["bytes_needed"] = sum(e - s for s, e in res["ranges"])
    res["file_size"] = total
    return res


def dump_map():
    models = []
    for t in TABLES:
        counts = [g for g in t["tags"] if g["name"] == "ShutterCount"]
        other = [g for g in t["tags"] if g["name"] != "ShutterCount"]
        sel = {"model_regex": t["model"], "source_line": t["line"]}
        for k in ("count", "prefix"):
            if k in t:
                sel[k] = t[k]
        for name, mid in t["models"]:
            models.append({
                "model": name,
                "model_id": None if mid is None else "0x%08x" % mid,
                "containers": ["CR3", "JPEG"] if t["table"].startswith(
                    ("CameraInfoR", "CameraInfoG5")) else ["CR2", "JPEG"],
                "makernote_tag": "0x000d", "table": t["table"], "select": sel,
                "obfuscated": False,
                "shutter_count": [
                    {k: v for k, v in g.items() if k != "name" and v is not None}
                    for g in counts],
                "other_tags": [
                    {k: v for k, v in g.items() if v is not None} for g in other],
            })
    for f in FILEINFO:
        for name, mid in f["models"]:
            models.append({
                "model": name, "model_id": "0x%08x" % mid,
                "containers": ["CR2", "TIFF", "JPEG"], "makernote_tag": "0x0093",
                "table": "FileInfo", "select": {"rule": f["select"]},
                "obfuscated": False,
                "shutter_count": [{k: f[k] for k in (
                    "offset", "format", "meaning", "confidence", "source_line")}],
                "other_tags": []})
    return {
        "source": SOURCE,
        "source_url": "https://github.com/exiftool/exiftool/blob/13.64/lib/"
                      "Image/ExifTool/Canon.pm",
        "notes": [
            "Offsets are byte offsets into the value of the named MakerNotes "
            "tag; integers use the TIFF byte order (little-endian on EOS).",
            "No value is encrypted or obfuscated.",
            "FileInfo index 23 (int16s at byte 46) is ShutterMode: "
            "0 mechanical, 1 EFCS, 2 electronic.",
            "source_line is the line in the Canon.pm of the tagged source.",
        ],
        "cr3_path": {
            "static": ["moov", "uuid 85c0b687-820f-11e0-8111-f4ce462b6a48",
                       "CMT1 (IFD0: Model)", "CMT3 (MakerNotes: firmware 0x0007,"
                       " model ID 0x0010; no CameraInfo)"],
            "camera_info": ["moov", "trak with stsd entry 'CTMD'",
                            "stsz + co64 -> one sample in mdat",
                            "CTMD record type 7/8/9", "block tag 0x927c",
                            "TIFF header + MakerNotes IFD", "tag 0x000d"]},
        "models": models,
        "no_shutter_count": [
            {"model": n, "model_id": None if i is None else "0x%08x" % i,
             "reason": r} for n, i, r in NO_COUNT],
    }


def main(argv):
    if argv[1:] == ["--dump-map"]:
        json.dump(dump_map(), sys.stdout, indent=1)
        sys.stdout.write("\n")
        return 0
    if len(argv) < 2:
        sys.stderr.write(__doc__)
        return 2
    rc = 0
    for path in argv[1:]:
        try:
            out = extract(path)
        except (ValueError, OSError, struct.error) as e:
            out, rc = {"error": str(e)}, 1
        out["file"] = path
        print(json.dumps(out))
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv))
