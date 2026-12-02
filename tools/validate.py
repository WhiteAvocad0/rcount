#!/usr/bin/env python3
"""Compare extract_count.py with ExifTool on every sample file.

  python3 -I validate.py [--samples research/samples.json] [--scan DIR]
                         [--exiftool "perl /path/to/exiftool"] [--json OUT]
                         [--ranges OUT]

Sample files are only read (by path); nothing in them is executed.  The
sample list is taken from samples.json (every string in it that resolves to
an existing file) and/or from --scan.  ExifTool 13.64 or later is needed to
check the R3, R7, R10, R100 and RP offsets; older versions report no count.

A CR3 keeps CameraInfo in the CTMD sample near the END of the file, so a
head-only sample cannot be checked.  For such a file this tool
  * lists the missing byte range in --ranges OUT (with the URL from
    an optional research/fetch_log.tsv download log), and
  * if "<sample>.ctmd" exists (exactly those bytes), rebuilds a sparse copy
    in a temporary directory and checks that instead.
"""
import argparse
import json
import os
import shlex
import shutil
import tempfile
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
import extract_count  # noqa: E402

EXTS = (".cr3", ".cr2", ".jpg", ".jpeg", ".tif", ".tiff")


def paths_from_json(node, base, out):
    if isinstance(node, dict):
        for v in node.values():
            paths_from_json(v, base, out)
    elif isinstance(node, list):
        for v in node:
            paths_from_json(v, base, out)
    elif isinstance(node, str) and node.lower().endswith(EXTS):
        for cand in (node, os.path.join(base, node),
                     os.path.join(base, os.pardir, node), os.path.join(ROOT, node),
                     os.path.join(ROOT, "samples", node)):
            if os.path.isfile(cand):
                out.add(os.path.abspath(cand))
                break


def fetch_log():
    """Map sample path -> (url, full size) from the downloader's log."""
    out, log = {}, os.path.join(ROOT, "research", "fetch_log.tsv")
    if os.path.isfile(log):
        with open(log) as f:
            for line in f:
                c = line.rstrip("\n").split("\t")
                if len(c) >= 5 and c[4].isdigit():
                    out[os.path.abspath(c[1])] = (c[2], int(c[4]))
    return out


def rebuild(path, ctmd, tmp):
    """Sparse copy of a head-only CR3 with its CTMD piece put in place."""
    piece = path + ".ctmd"
    if not os.path.isfile(piece) or os.path.getsize(piece) != ctmd["size"]:
        return None
    dst = os.path.join(tmp, "%04d_%s" % (len(os.listdir(tmp)), os.path.basename(path)))
    shutil.copyfile(path, dst)
    with open(dst, "r+b") as f, open(piece, "rb") as g:
        f.seek(ctmd["offset"])
        f.write(g.read())
    return dst


def exiftool(cmd, files):
    args = shlex.split(cmd) + [
        "-j", "-n", "-a", "-G1", "-Model", "-ShutterCount", "-ImageCount",
        "-CanonFirmwareVersion", "--"] + files
    p = subprocess.run(args, capture_output=True, text=True)
    try:
        rows = json.loads(p.stdout or "[]")
    except ValueError:
        rows = []
    return {os.path.abspath(r["SourceFile"]): r for r in rows}


def et_count(row):
    vals = [v for k, v in row.items() if k.endswith(":ShutterCount")]
    return vals[0] if vals else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--samples", default=os.path.join(ROOT, "research", "samples.json"))
    ap.add_argument("--scan", action="append", default=[])
    ap.add_argument("--exiftool", default="exiftool")
    ap.add_argument("--json")
    ap.add_argument("--ranges", help="write the missing CTMD byte ranges here")
    a = ap.parse_args()

    files = set()
    if os.path.isfile(a.samples):
        with open(a.samples) as f:
            paths_from_json(json.load(f), os.path.dirname(a.samples), files)
    for d in a.scan:
        for dp, _, fns in os.walk(d):
            files.update(os.path.abspath(os.path.join(dp, fn)) for fn in fns
                         if fn.lower().endswith(EXTS))
    files = sorted(files)
    if not files:
        print("no sample files found")
        return 2

    ver = subprocess.run(shlex.split(a.exiftool) + ["-ver"], capture_output=True,
                         text=True).stdout.strip()
    log, missing, tmp = fetch_log(), [], tempfile.mkdtemp(prefix="scval_")
    parsed, target = {}, {}
    for path in files:
        try:
            mine = extract_count.extract(path)
            ctmd = mine.get("ctmd")
            if ctmd and ctmd["offset"] + ctmd["size"] > mine["file_size"]:
                rebuilt = rebuild(path, ctmd, tmp)
                if rebuilt:
                    mine = extract_count.extract(rebuilt)
                    mine["rebuilt"] = True
                    target[path] = rebuilt
                else:
                    url, full = log.get(path, (None, None))
                    missing.append({"sample": path, "url": url, "full_size": full,
                                    "offset": ctmd["offset"], "size": ctmd["size"],
                                    "http_range": "bytes=%d-%d" % (
                                        ctmd["offset"],
                                        ctmd["offset"] + ctmd["size"] - 1),
                                    "save_as": path + ".ctmd"})
        except Exception as e:  # report every parser failure as a result
            mine = {"error": "%s: %s" % (type(e).__name__, e)}
        parsed[path] = mine

    et, todo = {}, [target.get(p, p) for p in files]
    for i in range(0, len(todo), 200):
        et.update(exiftool(a.exiftool, todo[i:i + 200]))
    shutil.rmtree(tmp, ignore_errors=True)

    rows, agree, differ, both_none, errors, unchecked = [], 0, 0, 0, 0, 0
    need = []
    absent = {m["sample"] for m in missing}
    for path in files:
        mine = parsed[path]
        ref = et.get(os.path.abspath(target.get(path, path)), {})
        theirs = et_count(ref)
        ours = mine.get("shutter_count")
        if "error" in mine:
            status = "ERROR"
            errors += 1
        elif path in absent:
            status = "no-ctmd"
            unchecked += 1
        elif ours == theirs:
            status = "agree" if ours is not None else "both-none"
            agree += ours is not None
            both_none += ours is None
        else:
            status = "DIFFER"
            differ += 1
        if ours is not None:
            need.append(mine.get("bytes_needed", 0))
        rows.append({
            "file": os.path.relpath(path, ROOT), "status": status,
            "model": mine.get("model") or next(
                (v for k, v in ref.items() if k.endswith(":Model")), None),
            "firmware": mine.get("firmware"), "table": mine.get("table"),
            "parser": ours, "exiftool": theirs,
            "other": mine.get("other"), "bytes_needed": mine.get("bytes_needed"),
            "ranges": mine.get("ranges"), "ctmd": mine.get("ctmd"),
            "camera_info": mine.get("camera_info"),
            "note": mine.get("note") or mine.get("error")})

    for r in rows:
        print("%-9s %-24s fw=%-6s %-16s parser=%-8s exiftool=%-8s need=%-7s %s%s" % (
            r["status"], r["model"], r["firmware"], r["table"], r["parser"],
            r["exiftool"], r["bytes_needed"], r["file"],
            "  [" + r["note"] + "]" if r["note"] else ""))
    summary = {"exiftool_version": ver, "files": len(files), "agree": agree,
               "both_none": both_none, "differ": differ, "errors": errors,
               "head_only_unchecked": unchecked,
               "max_bytes_needed_for_a_count": max(need) if need else None}
    print(json.dumps(summary))
    if a.json:
        with open(a.json, "w") as f:
            json.dump({"summary": summary, "rows": rows}, f, indent=1)
    if a.ranges:
        with open(a.ranges, "w") as f:
            json.dump(missing, f, indent=1)
    return 1 if differ or errors else 0


if __name__ == "__main__":
    sys.exit(main())
