import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

// Pure-Node crisp RGBA PNG icon & Microsoft Store MSIX asset generator (zero native deps required)
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const outDir = path.resolve(__dirname, '../build-resources');
const appxDir = path.join(outDir, 'appx');
fs.mkdirSync(outDir, { recursive: true });
fs.mkdirSync(appxDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const t = Buffer.from(type, 'ascii');
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([t, data])), 0);
  return Buffer.concat([len, t, data, crcBuf]);
}

function encodePng(width, height, raw) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([sig, chunk('IHDR', ihdr), chunk('IDAT', idat), chunk('IEND', Buffer.alloc(0))]);
}

function isMonitorGlyph(nx, ny) {
  const inOuterRect = nx >= 0.19 && nx <= 0.81 && ny >= 0.22 && ny <= 0.65;
  const inInnerRect = nx >= 0.25 && nx <= 0.75 && ny >= 0.28 && ny <= 0.59;
  const inStandStem = nx >= 0.46 && nx <= 0.54 && ny >= 0.65 && ny <= 0.75;
  const inStandBase = nx >= 0.34 && nx <= 0.66 && ny >= 0.74 && ny <= 0.80;
  const distCenter = Math.hypot(nx - 0.5, ny - 0.435);
  const inCenterNode = distCenter <= 0.08;
  const inOuterRing = distCenter >= 0.115 && distCenter <= 0.145;
  return (inOuterRect && !inInnerRect) || inStandStem || inStandBase || inCenterNode || inOuterRing;
}

/**
 * Render DeskBridge icon artwork into an RGBA PNG buffer.
 * Supports square or rectangular dimensions, optional solid background, padding, and monochrome badge mode.
 */
function createIconPng(width, height = width, options = {}) {
  const {
    monochrome = false,
    background = null, // e.g. [2, 6, 23, 255] (#020617)
    padding = 0, // fraction of min(width, height)
  } = options;

  const raw = Buffer.alloc(height * (width * 4 + 1));
  const minDim = Math.min(width, height);
  const iconSize = Math.max(1, Math.round(minDim * (1 - padding * 2)));
  const offsetX = Math.floor((width - iconSize) / 2);
  const offsetY = Math.floor((height - iconSize) / 2);
  const rCorner = iconSize * 0.22;

  for (let y = 0; y < height; y++) {
    const rowStart = y * (width * 4 + 1);
    raw[rowStart] = 0; // filter none

    for (let x = 0; x < width; x++) {
      const idx = rowStart + 1 + x * 4;
      const lx = x - offsetX;
      const ly = y - offsetY;
      const inIconBox = lx >= 0 && lx < iconSize && ly >= 0 && ly < iconSize;

      let r = background ? background[0] : 0;
      let g = background ? background[1] : 0;
      let b = background ? background[2] : 0;
      let a = background ? background[3] : 0;

      if (inIconBox) {
        const nx = lx / iconSize;
        const ny = ly / iconSize;

        if (monochrome) {
          if (isMonitorGlyph(nx, ny)) {
            r = 255;
            g = 255;
            b = 255;
            a = 255;
          }
        } else {
          // Rounded rect mask for the icon badge
          const cx = Math.min(lx, iconSize - 1 - lx);
          const cy = Math.min(ly, iconSize - 1 - ly);
          let inside = true;
          if (cx < rCorner && cy < rCorner) {
            const dx = rCorner - cx;
            const dy = rCorner - cy;
            if (dx * dx + dy * dy > rCorner * rCorner) inside = false;
          }

          if (inside) {
            // Rich sky-to-cyan gradient background
            r = Math.round(14 + (6 - 14) * ny + (56 - 14) * nx * 0.6);
            g = Math.round(116 + (182 - 116) * ((nx + ny) / 2));
            b = Math.round(233 + (212 - 233) * ny);
            a = 255;

            if (isMonitorGlyph(nx, ny)) {
              r = 255;
              g = 255;
              b = 255;
            }
          }
        }
      }

      raw[idx] = r;
      raw[idx + 1] = g;
      raw[idx + 2] = b;
      raw[idx + 3] = a;
    }
  }

  return encodePng(width, height, raw);
}

// Standard Electron desktop & tray icons
fs.writeFileSync(path.join(outDir, 'icon.png'), createIconPng(512, 512));
fs.writeFileSync(path.join(outDir, 'tray.png'), createIconPng(32, 32));

// Microsoft Store MSIX visual assets (desktop/build-resources/appx/)
const slateBg = [2, 6, 23, 255]; // #020617
const msixAssets = [
  ['StoreLogo.png', createIconPng(50, 50)],
  ['Square44x44Logo.png', createIconPng(44, 44)],
  ['Square150x150Logo.png', createIconPng(150, 150, { background: slateBg, padding: 0.14 })],
  ['Wide310x150Logo.png', createIconPng(310, 150, { background: slateBg, padding: 0.14 })],
  ['SmallTile.png', createIconPng(71, 71, { background: slateBg, padding: 0.12 })],
  ['LargeTile.png', createIconPng(310, 310, { background: slateBg, padding: 0.18 })],
  ['BadgeLogo.png', createIconPng(24, 24, { monochrome: true, padding: 0.08 })],
  ['SplashScreen.png', createIconPng(620, 300, { background: slateBg, padding: 0.16 })],
];

for (const [name, buf] of msixAssets) {
  fs.writeFileSync(path.join(appxDir, name), buf);
}

console.log('Generated DeskBridge app icons & MSIX Store assets in build-resources/');
