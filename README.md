# RCount

Reads the **total shutter count** that Canon cameras write into the maker notes of their CR3 and JPEG files: mechanical and electronic frames combined, as the camera stores it.

This is the parser behind **<https://rcount.app>**, where it runs entirely in the browser: the photo is never uploaded. The repository holds the logic only (parser, reference implementation, research notes and tests), not the website.

## RCount Desktop

**RCount Desktop** reads the count straight from your camera, over USB or the camera's own Wi-Fi. It is a free app for Mac and Windows, in [`desktop/`](desktop/).

**[Download for Mac](https://github.com/WhiteAvocad0/rcount/releases/latest/download/RCount-Desktop-mac.dmg)** (macOS 11 or later, Apple silicon and Intel) · **[Download for Windows](https://github.com/WhiteAvocad0/rcount/releases/latest/download/RCount-Desktop-windows.exe)** (Windows 10 or 11, 64-bit) · [release notes](https://github.com/WhiteAvocad0/rcount/releases/latest)

<p align="center">
  <img src="docs/screenshots/desktop-result.png" alt="RCount Desktop showing an EOS R5 with a total shutter count of 113,361, read from the newest photo and matching the camera's counter" width="720">
</p>

- **Reads the camera itself.** EOS R bodies report their count rounded up to the next 1,000, and the app shows the range the true count lies in.
- **Then gets the exact count.** For models that save it in their photos, it reads only the needed parts of the newest photo on the card and checks the number against the camera's counter.
- **Works for cameras whose photos have no count**, such as the EOS R5 Mark II, R1 and R6 Mark III, in steps of 1,000.
- **No cable needed.** Join the Wi-Fi network your camera makes, the way Canon's phone app does, and press Connect. Tested on the EOS R5; other EOS R cameras are expected to work.
- **Read-only and private.** It sends only read commands and never changes a camera setting or the card. It never connects to the internet: Wi-Fi reading talks only to your camera, and only when you press Connect.

The apps aren't code-signed yet. On a Mac, the first time you open it, go to **System Settings → Privacy & Security** and click **Open Anyway**. On Windows, if SmartScreen appears, click **More info → Run anyway**. Details, the full camera list and build instructions are in [`desktop/README.md`](desktop/README.md).

## Supported cameras

Tested against ExifTool on real sample files:

| Model | Notes |
|---|---|
| EOS R3 | |
| EOS R5, EOS R6 | |
| EOS R6 Mark II, EOS R8, EOS R50 | the R8 and R50 have no fully mechanical shutter |
| EOS R7, EOS R10 | |
| EOS R100 | no fully mechanical shutter |
| EOS RP | firmware 1.6.0 or later |

A table for the PowerShot G5 X Mark II (and EOS RP firmware 1.0.1) is also read, but has not been checked on real files.

These cameras **don't store a shutter count** in their photos, so there is nothing to read: EOS R, Ra, R1, R5 Mark II, R5 C, R6 Mark III, R8 Mark II, R50 V, the EOS M series and other PowerShots. No count is documented for EOS DSLR files either. The parser says so with a reason instead of guessing.

The full map, with offsets, confidence and sources, is in [`research/canon-shuttercount-map.md`](research/canon-shuttercount-map.md) (machine-readable: [`.json`](research/canon-shuttercount-map.json)).

## How it works

The count is a 32-bit integer at a per-model offset inside Canon MakerNotes tag `0x000d` (CameraInfo). Getting there:

- **CR3** (ISO-BMFF): `moov` → Canon `uuid` box → `CMT1`/`CMT2`/`CMT3` for model, date and firmware. CameraInfo is not in the head: the parser follows the `CTMD` metadata track (`stsz` + `co64`) to its one sample in `mdat`, usually near the end of the file, whose records hold a second MakerNotes block with CameraInfo.
- **JPEG**: `APP1` Exif → IFD0 → ExifIFD → MakerNote (`0x927c`) → CameraInfo.

The file is never read whole. The parser reads the first 128 KiB, then only the ranges the metadata points to: for a CR3 that is one more block of about 40 to 125 KB. Hard limits (16 reads, 16 MiB per read, 32 MiB in total, a step limit on parsing) keep a damaged or hostile file from hanging the page.

## Usage

Browser (any ES module setup; no dependencies):

```js
import { readShutterCount } from './parser/index.js';

const res = await readShutterCount(file);   // a File or Blob, e.g. from <input type="file">
if (res.supported) console.log(res.model, res.firmware, res.shutterCount);
else console.log(res.reason);
```

`readShutterCount` never throws for unsupported or damaged files. The result has `model`, `firmware`, `shutterCount`, `shutterMode`, `dateTimeOriginal`, `fileType`, `confidence`, `counts` (what the number includes), `supported`, `reason` and the byte ranges read (`reads`, `bytesRead`).

Node 18 or later:

```
$ node examples/node-cli.mjs photo.CR3
model:    Canon EOS R5
firmware: 1.3.1
count:    2223 (mechanical and electronic shutter frames combined)
```

Python reference parser (standard library only), one JSON object per file:

```
python3 -I tools/extract_count.py photo.CR3
```

## Tests

```
node tests/synthetic_jpeg.mjs     # JPEG path on a file built in memory
node tests/fuzz_parser.mjs        # 6,000 damaged and hostile files; no throw, bounded reads and time
node tests/run_parser.mjs         # parser vs ExifTool on real photos
```

or `npm test` for all three. The first two need nothing but Node. Sample photos are not in this repository, so `run_parser.mjs` skips with a message unless it finds photos under `samples/` (compared with `tools/extract_count.py`) or a list passed with `--samples LIST.json` (default `research/samples.json`; entries name a photo and its `exiftool_shuttercount`). Both locations are git-ignored. [`research/SOURCES.md`](research/SOURCES.md) lists the public sources the parser was checked on.

`python3 -I tools/validate.py --scan samples` compares the reference parser with a local ExifTool. Use ExifTool 13.64 or later: older versions report no count for the R3, R7, R10, R100 and RP.

Treat sample photos as untrusted data: read them, never execute anything from them.

## Adding a camera

Open an issue with:

1. the model and firmware version,
2. a sample CR3 or JPEG straight from the camera, or a link to one on a public source such as raw.pixls.us,
3. the value ExifTool 13.64+ reports: `exiftool -ee -ShutterCount photo.CR3`.

**Never commit photos**, and strip personal metadata (serial number, owner name, GPS) from anything you share publicly. A count that another tool shows for your camera can be reported with the cross-check issue form, which rcount.app pre-fills.

## Credits

Tag locations are documented by [ExifTool](https://exiftool.org) by Phil Harvey and its contributors (`Canon.pm` v5.09, ExifTool 13.64); the people and forum threads behind each offset are named in the research notes. This project is an independent implementation and contains no ExifTool code.

Canon and EOS are trademarks of Canon Inc. This project is not affiliated with, endorsed by or sponsored by Canon.

## License

[MIT](LICENSE)
