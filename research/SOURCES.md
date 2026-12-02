# Sample RAW sources and licences

Collected 2026-12-02 for shutter-count analysis: ~244 MB, 101 files, 21 models. The photos and the per-file
index (`samples.json`) are not part of this repository; this page credits where they came from.

| Source | URL | Licence | Redistributable | Used for |
|---|---|---|---|---|
| raw.pixls.us | https://raw.pixls.us/data/Canon/ | CC0 1.0 (uploaders declare: "I hereby release it under the CC0 license into the public domain") | yes | R, RP, R3, R5, R5 II, R6, R6 II, R6 III, R7, R8, R10, R50, R50 V, R100, M50, M50 II, M6 II, M200 |
| RawDB (dnglab) | https://rawdb.dnglab.org/sets/Canon (API `/api/sets/Canon/<model>`, files `/api/download/Canon/<model>/<path>`) | CC0 1.0 per set (each listed set was marked "CC0 1.0"; many sets mirror raw.pixls.us) | yes | Ra, R5 C, plus extra bodies of R, R6 II, R7, R10, R100, M200, M50 II, M6 II |
| Photography Blog review samples | https://www.photographyblog.com/reviews/<camera>_review (files on img.photographyblog.com) | Copyright Photo 360 Ltd, "All rights reserved" | **no - analysis-only, do not redistribute** | R1 (only source found), second bodies for most other models |

Not used: Wikimedia Commons (does not accept CR3 uploads; none found), DPReview / Imaging Resource / Canon galleries (not needed).

## Notes

- RawDB rate-limits hard (HTTP 429 after ~10 quick requests); pace at >= 30 s per request.
- Files named `sparse_*` are partial downloads: first 2 MiB + the CTMD metadata chunk, written at their true
  offsets into a file of the original logical size (image payload zero-filled). They are NOT decodable images.
  `full_*` are complete files kept to verify that sparse copies give identical exiftool output (they do, for 5/5).
- Finding: the first 2 MiB alone never yields `ShutterCount`. Where exiftool reports it (R5, R6, R6 II, R8, R50),
  it comes from the CTMD timed-metadata track (`exiftool -ee`, group Track4), stored in the last ~40-125 KB of the
  file. The moov box at the start gives the CTMD offset/size (trak with `CTMD` sample entry: `co64` + `stsz`).
- exiftool decodes no ShutterCount for R, RP, Ra, R1, R3, R5 II, R5 C, R6 III, R7, R10, R50 V, R100, M50, M50 II,
  M6 II, M200 (CTMD is present in the samples, so any counter there is undecoded). R6 III exposes `Canon:ImageCount`.
- The sample files embed camera serial numbers (as shot). Serial numbers are deliberately not recorded in any
  file under `research/`; "body A/B" labels in `samples.json` only distinguish bodies within a model.
- Downloaded files are untrusted data: never execute; run tools from `tools/` with `python3 -I`.
