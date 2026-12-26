import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

// Pure-Node opaque 1024x1024 iOS AppIcon + Asset Catalog generator (zero native deps required)
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '../DeskBridge/Resources/Assets.xcassets');
const appIconDir = path.join(assetsDir, 'AppIcon.appiconset');
const accentDir = path.join(assetsDir, 'AccentColor.colorset');
const launchBgDir = path.join(assetsDir, 'LaunchBackground.colorset');

fs.mkdirSync(appIconDir, { recursive: true });
fs.mkdirSync(accentDir, { recursive: true });
fs.mkdirSync(launchBgDir, { recursive: true });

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

function encodeOpaqueRgbPng(width, height, rawRgb) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB (strictly opaque, no alpha channel — App Store requirement)
  const idat = zlib.deflateSync(rawRgb, { level: 9 });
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

function createFullBleedIcon(size) {
  const raw = Buffer.alloc(size * (size * 3 + 1));
  // Subtle supersampling on edges is unnecessary for crisp geometric icon at 1024,
  // use 2x2 multisampling for silky curved ring edges.
  for (let y = 0; y < size; y++) {
    const rowStart = y * (size * 3 + 1);
    raw[rowStart] = 0; // filter none
    for (let x = 0; x < size; x++) {
      let rAcc = 0;
      let gAcc = 0;
      let bAcc = 0;
      for (let sy = 0; sy < 2; sy++) {
        const ny = (y + (sy + 0.5) * 0.5) / size;
        for (let sx = 0; sx < 2; sx++) {
          const nx = (x + (sx + 0.5) * 0.5) / size;
          // DeskBridge sky-to-cyan gradient (matching desktop/scripts/generate-icons.mjs)
          let r = 14 + (6 - 14) * ny + (56 - 14) * nx * 0.6;
          let g = 116 + (182 - 116) * ((nx + ny) / 2);
          let b = 233 + (212 - 233) * ny;
          if (isMonitorGlyph(nx, ny)) {
            r = 255;
            g = 255;
            b = 255;
          }
          rAcc += r;
          gAcc += g;
          bAcc += b;
        }
      }
      const idx = rowStart + 1 + x * 3;
      raw[idx] = Math.min(255, Math.max(0, Math.round(rAcc / 4)));
      raw[idx + 1] = Math.min(255, Math.max(0, Math.round(gAcc / 4)));
      raw[idx + 2] = Math.min(255, Math.max(0, Math.round(bAcc / 4)));
    }
  }
  return encodeOpaqueRgbPng(size, size, raw);
}

fs.writeFileSync(path.join(appIconDir, 'AppIcon-1024.png'), createFullBleedIcon(1024));

fs.writeFileSync(
  path.join(assetsDir, 'Contents.json'),
  JSON.stringify(
    {
      info: {
        author: 'xcode',
        version: 1,
      },
    },
    null,
    2,
  ) + '\n',
);

fs.writeFileSync(
  path.join(appIconDir, 'Contents.json'),
  JSON.stringify(
    {
      images: [
        {
          filename: 'AppIcon-1024.png',
          idiom: 'universal',
          platform: 'ios',
          size: '1024x1024',
        },
      ],
      info: {
        author: 'xcode',
        version: 1,
      },
    },
    null,
    2,
  ) + '\n',
);

// AccentColor #38BDF8 (sky-400)
fs.writeFileSync(
  path.join(accentDir, 'Contents.json'),
  JSON.stringify(
    {
      colors: [
        {
          color: {
            'color-space': 'srgb',
            components: {
              alpha: '1.000',
              blue: '0.973',
              green: '0.741',
              red: '0.220',
            },
          },
          idiom: 'universal',
        },
      ],
      info: {
        author: 'xcode',
        version: 1,
      },
    },
    null,
    2,
  ) + '\n',
);

// LaunchBackground #020617 (slate-950)
fs.writeFileSync(
  path.join(launchBgDir, 'Contents.json'),
  JSON.stringify(
    {
      colors: [
        {
          color: {
            'color-space': 'srgb',
            components: {
              alpha: '1.000',
              blue: '0.090',
              green: '0.024',
              red: '0.008',
            },
          },
          idiom: 'universal',
        },
      ],
      info: {
        author: 'xcode',
        version: 1,
      },
    },
    null,
    2,
  ) + '\n',
);

console.log('Generated opaque 1024x1024 AppIcon and Asset Catalog in ios/DeskBridge/Resources/Assets.xcassets');
