// The Microsoft Store (MSIX) logo set: which files exist, at which sizes, and
// how they are drawn from icons/app-icon.svg.
//
//   node scripts/msix-assets.mjs      regenerate msix/Assets/*.png
//
// Rasterising is done by the pinned Tauri CLI (`tauri icon --png`), so this
// needs `npm ci --ignore-scripts` and nothing else. The PNGs are committed;
// building the package does not run this script.

import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { deflateSync, inflateSync } from 'node:zlib';

const desktop = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const ASSETS_DIR = join(desktop, 'msix', 'Assets');
const ICON_SVG = join(desktop, 'icons', 'app-icon.svg');

const SCALES = [100, 125, 150, 200, 400];
const TARGET_SIZES = [16, 24, 32, 48, 256];

// art 'icon'  : the app icon as drawn, a dark rounded tile with clear corners.
//               Used where Windows shows the image without a plate.
// art 'tile'  : the same drawing on an opaque, full-bleed square of the tile's
//               colour, the drawing filling `fill` of the height. Used for
//               Start tiles and plated icons. It is opaque so that it reads
//               the same wherever it is shown; the manifest's BackgroundColor
//               is the same colour, so a plate around it is seamless.
const LOGOS = [
  { name: 'Square44x44Logo', width: 44, height: 44, art: 'tile', fill: 0.8, targetSizes: true },
  { name: 'Square71x71Logo', width: 71, height: 71, art: 'tile', fill: 0.56 },
  { name: 'Square150x150Logo', width: 150, height: 150, art: 'tile', fill: 0.5 },
  { name: 'Wide310x150Logo', width: 310, height: 150, art: 'tile', fill: 0.5 },
  { name: 'Square310x310Logo', width: 310, height: 310, art: 'tile', fill: 0.5 },
  { name: 'StoreLogo', width: 50, height: 50, art: 'icon' },
];

/** Every PNG the package carries, with the pixel size each must have. */
export function expectedAssets() {
  const files = [];
  for (const logo of LOGOS) {
    for (const scale of SCALES) {
      files.push({
        logo: logo.name,
        file: `${logo.name}.scale-${scale}.png`,
        width: Math.round((logo.width * scale) / 100),
        height: Math.round((logo.height * scale) / 100),
        art: logo.art,
        fill: logo.fill,
      });
    }
    if (logo.targetSizes) {
      for (const size of TARGET_SIZES) {
        for (const form of ['', '_altform-unplated', '_altform-lightunplated']) {
          files.push({
            logo: logo.name,
            file: `${logo.name}.targetsize-${size}${form}.png`,
            width: size,
            height: size,
            art: 'icon',
          });
        }
      }
    }
  }
  return files;
}

/** The fill of the icon's dark tile; the manifest's BackgroundColor must equal it. */
export function iconTileColor() {
  return splitIcon(readFileSync(ICON_SVG, 'utf8')).tileColor;
}

function splitIcon(svg) {
  const rects = svg.match(/<rect\b[^>]*\/>/g) ?? [];
  const viewBox = /viewBox="0 0 (\d+) (\d+)"/.exec(svg);
  const fill = rects.length === 1 ? /fill="(#[0-9A-Fa-f]{6})"/.exec(rects[0]) : null;
  if (!fill || !viewBox || viewBox[1] !== viewBox[2]) {
    throw new Error(`${ICON_SVG}: expected a square viewBox at 0 0 and exactly one <rect> (the tile) with a #rrggbb fill`);
  }
  return { tileColor: fill[1].toUpperCase(), tile: rects[0], viewBox: viewBox[0], size: Number(viewBox[1]) };
}

// The drawing inside the tile spans this share of the icon's viewBox (corner
// marks at 196..828 plus half their 28-unit stroke), centred.
const GLYPH_EXTENT = (828 - 196 + 28) / 1024;

function tileSvg(svg, fill) {
  const { tile, tileColor, viewBox, size } = splitIcon(svg);
  const box = (size * GLYPH_EXTENT) / fill;
  const origin = (size - box) / 2;
  const fullBleed = `<rect x="${origin}" y="${origin}" width="${box}" height="${box}" fill="${tileColor}"/>`;
  return svg.replace(tile, fullBleed).replace(viewBox, `viewBox="${origin} ${origin} ${box} ${box}"`);
}

function rasterise(svgText, sizes, work) {
  const dir = mkdtempSync(join(work, 'r-'));
  const source = join(dir, 'source.svg');
  writeFileSync(source, svgText);
  const cli = join(desktop, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
  execFileSync(process.execPath, [cli, 'icon', source, '-o', dir, '--png', sizes.join(',')], {
    cwd: desktop,
    stdio: ['ignore', 'ignore', 'inherit'],
  });
  return (size) => readFileSync(join(dir, `${size}x${size}.png`));
}

// Minimal PNG support, enough to centre a square 8-bit RGBA render on a wider
// canvas of its own edge colour (the wide tile).

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/** Width and height from a PNG's IHDR, or null when the bytes are not a PNG. */
export function pngSize(bytes) {
  if (bytes.length < 24 || !bytes.subarray(0, 8).equals(PNG_SIGNATURE) || bytes.toString('latin1', 12, 16) !== 'IHDR') return null;
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
}

function decodeRgba(bytes) {
  const size = pngSize(bytes);
  if (!size || bytes[24] !== 8 || bytes[25] !== 6 || bytes[28] !== 0) throw new Error('expected a non-interlaced 8-bit RGBA PNG');
  const idat = [];
  for (let at = 8; at < bytes.length; ) {
    const length = bytes.readUInt32BE(at);
    if (bytes.toString('latin1', at + 4, at + 8) === 'IDAT') idat.push(bytes.subarray(at + 8, at + 8 + length));
    at += 12 + length;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = size.width * 4;
  const pixels = Buffer.alloc(stride * size.height);
  for (let y = 0; y < size.height; y++) {
    const filter = raw[y * (stride + 1)];
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let x = 0; x < stride; x++) {
      const left = x >= 4 ? pixels[y * stride + x - 4] : 0;
      const up = y > 0 ? pixels[(y - 1) * stride + x] : 0;
      const upLeft = x >= 4 && y > 0 ? pixels[(y - 1) * stride + x - 4] : 0;
      let predicted = 0;
      if (filter === 1) predicted = left;
      else if (filter === 2) predicted = up;
      else if (filter === 3) predicted = (left + up) >> 1;
      else if (filter === 4) {
        const p = left + up - upLeft;
        const [a, b, c] = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - upLeft)];
        predicted = a <= b && a <= c ? left : b <= c ? up : upLeft;
      } else if (filter !== 0) throw new Error(`unknown PNG filter ${filter}`);
      pixels[y * stride + x] = (line[x] + predicted) & 0xff;
    }
  }
  return { ...size, pixels };
}

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function chunk(type, data) {
  const body = Buffer.concat([Buffer.from(type, 'latin1'), data]);
  let crc = 0xffffffff;
  for (const byte of body) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  const out = Buffer.alloc(body.length + 8);
  out.writeUInt32BE(data.length, 0);
  body.copy(out, 4);
  out.writeUInt32BE((crc ^ 0xffffffff) >>> 0, body.length + 4);
  return out;
}

function encodeRgba({ width, height, pixels }) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 6, 0, 0, 0], 8);
  const raw = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y++) pixels.copy(raw, y * (width * 4 + 1) + 1, y * width * 4, (y + 1) * width * 4);
  return Buffer.concat([PNG_SIGNATURE, chunk('IHDR', header), chunk('IDAT', deflateSync(raw, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}

function centreOnWidth(squarePng, width) {
  const square = decodeRgba(squarePng);
  // Fill with the render's top-left pixel: the opaque tile colour.
  const pixels = Buffer.alloc(width * square.height * 4, square.pixels.subarray(0, 4));
  const offset = Math.floor((width - square.width) / 2);
  for (let y = 0; y < square.height; y++) {
    square.pixels.copy(pixels, (y * width + offset) * 4, y * square.width * 4, (y + 1) * square.width * 4);
  }
  return encodeRgba({ width, height: square.height, pixels });
}

function generate() {
  const svg = readFileSync(ICON_SVG, 'utf8');
  const assets = expectedAssets();
  const work = mkdtempSync(join(tmpdir(), 'rcount-msix-assets-'));
  try {
    // One rasteriser run per distinct drawing.
    const drawings = new Map();
    for (const asset of assets) {
      const key = asset.art === 'icon' ? 'icon' : `tile:${asset.fill}`;
      if (!drawings.has(key)) drawings.set(key, { svg: asset.art === 'icon' ? svg : tileSvg(svg, asset.fill), sizes: new Set(), assets: [] });
      drawings.get(key).sizes.add(asset.height);
      drawings.get(key).assets.push(asset);
    }
    mkdirSync(ASSETS_DIR, { recursive: true });
    for (const file of readdirSync(ASSETS_DIR)) if (file.endsWith('.png')) rmSync(join(ASSETS_DIR, file));
    for (const drawing of drawings.values()) {
      const render = rasterise(drawing.svg, [...drawing.sizes], work);
      for (const asset of drawing.assets) {
        const square = render(asset.height);
        writeFileSync(join(ASSETS_DIR, asset.file), asset.width === asset.height ? square : centreOnWidth(square, asset.width));
      }
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`Wrote ${assets.length} PNGs to ${ASSETS_DIR}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) generate();
