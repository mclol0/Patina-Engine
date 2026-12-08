// Headless Chromium WebGL2 runtime smoke, shadow-pixel, local-lamp, emissive-PostBloom, and 2x
// fresh-load SHA-256 determinism verification for Patina Phase 2 3D M2–M5 (`first_light_3d`).
// Serves the wasm-bindgen web bundle on an ephemeral localhost port, forces WebGL2
// (disabling WebGPU so wgpu's WebGL2/glow backend + `#version 300 es` shaders execute in real
// Chromium), logs Playwright package provenance AND `browser.version()`, waits for
// `[first_light_3d_ready]`, asserts `backend=Some(Gl)` + `submeshes >= 10` + `local_lights=5` +
// `shadow_passes=2` + `bloom_levels>0` + `0` console/page/WebGL errors or `GL_INVALID` warnings,
// exercises all 3 `Tab` shading modes, pauses the diurnal sun clock (`Space`) at
// `frozen_hour = 9.7500, frozen_secs = 35100.0, arm_angle = 0.2500`, exercises all 3 `KeyC`
// shadow modes, exercises all 3 `KeyL` local-lamp/PostBloom modes (`post_lights_drawn=0` in every
// mode!), pixel-asserts cast-shadow darkening (`>= 0.08`), local-lamp floor illumination (`g=1` vs
// `g=0`), and Kawase `PostBloom` beacon halo brightening (`Bloom On` vs `Bloom Off`), and verifies
// 2x fresh-load `?smoke_clock=9.75` screenshot SHA-256 byte-identity!

import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join } from 'node:path';
import { createRequire } from 'node:module';
import { inflateSync } from 'node:zlib';

const playwrightPkg = process.env.PATINA_PLAYWRIGHT_PKG || '/home/ubuntu/dbzfe-gfx/gfx/package.json';
const require = createRequire(playwrightPkg);
const { chromium } = require('playwright');
const pwMeta = require('playwright/package.json');

const webDir = process.argv[2];
const screenshotOut = process.argv[3] || '/home/ubuntu/WorkDIR/engine-wt/m2_webgl2_chromium_smoke.png';
if (!webDir) {
  console.error('Usage: node tools/m2_verify/webgl2_smoke_m2.mjs <web_bundle_dir> [screenshot_out]');
  process.exit(2);
}

function decodePngRgba8(pngBuf) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  if (pngBuf.length < 33 || !pngBuf.subarray(0, 8).equals(sig)) {
    throw new Error('Invalid PNG signature');
  }
  let pos = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  const idatParts = [];
  while (pos + 8 <= pngBuf.length) {
    const len = pngBuf.readUInt32BE(pos);
    const tag = pngBuf.toString('ascii', pos + 4, pos + 8);
    const payload = pngBuf.subarray(pos + 8, pos + 8 + len);
    pos += 12 + len;
    if (tag === 'IHDR') {
      width = payload.readUInt32BE(0);
      height = payload.readUInt32BE(4);
      bitDepth = payload[8];
      colorType = payload[9];
    } else if (tag === 'IDAT') {
      idatParts.push(payload);
    } else if (tag === 'IEND') {
      break;
    }
  }
  if (bitDepth !== 8 || (colorType !== 6 && colorType !== 2)) {
    throw new Error(`Unsupported PNG bitDepth=${bitDepth} colorType=${colorType}`);
  }
  const bpp = colorType === 6 ? 4 : 3;
  const stride = width * bpp;
  const raw = inflateSync(Buffer.concat(idatParts));
  const out = new Uint8Array(width * height * 4);
  let prevRow = new Uint8Array(stride);
  for (let y = 0; y < height; y += 1) {
    const rowOff = y * (stride + 1);
    const fType = raw[rowOff];
    const row = new Uint8Array(raw.subarray(rowOff + 1, rowOff + 1 + stride));
    if (fType === 1) {
      for (let i = bpp; i < stride; i += 1) row[i] = (row[i] + row[i - bpp]) & 0xff;
    } else if (fType === 2) {
      for (let i = 0; i < stride; i += 1) row[i] = (row[i] + prevRow[i]) & 0xff;
    } else if (fType === 3) {
      for (let i = 0; i < stride; i += 1) {
        const left = i >= bpp ? row[i - bpp] : 0;
        row[i] = (row[i] + ((left + prevRow[i]) >> 1)) & 0xff;
      }
    } else if (fType === 4) {
      for (let i = 0; i < stride; i += 1) {
        const a = i >= bpp ? row[i - bpp] : 0;
        const b = prevRow[i];
        const c = i >= bpp ? prevRow[i - bpp] : 0;
        const p = a + b - c;
        const pa = Math.abs(p - a);
        const pb = Math.abs(p - b);
        const pc = Math.abs(p - c);
        const pr = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
        row[i] = (row[i] + pr) & 0xff;
      }
    }
    prevRow = row;
    for (let x = 0; x < width; x += 1) {
      const dst = (y * width + x) * 4;
      const src = x * bpp;
      out[dst] = row[src];
      out[dst + 1] = row[src + 1];
      out[dst + 2] = row[src + 2];
      out[dst + 3] = bpp === 4 ? row[src + 3] : 255;
    }
  }
  return { width, height, rgba: out };
}

function srgbToLinear(u8) {
  const c = u8 / 255.0;
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function patchLinearLuma(decoded, cx, cy, halfRadius = 2) {
  let sum = 0.0;
  let count = 0;
  for (let dy = -halfRadius; dy <= halfRadius; dy += 1) {
    const y = Math.min(Math.max(cy + dy, 0), decoded.height - 1);
    for (let dx = -halfRadius; dx <= halfRadius; dx += 1) {
      const x = Math.min(Math.max(cx + dx, 0), decoded.width - 1);
      const off = (y * decoded.width + x) * 4;
      const r = srgbToLinear(decoded.rgba[off]);
      const g = srgbToLinear(decoded.rgba[off + 1]);
      const b = srgbToLinear(decoded.rgba[off + 2]);
      sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
      count += 1;
    }
  }
  return sum / Math.max(count, 1);
}

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.png': 'image/png',
};

const server = createServer(async (req, res) => {
  try {
    const cleanUrl = (req.url || '/').split('?')[0];
    const rel = cleanUrl === '/' ? 'index.html' : cleanUrl.replace(/^\/+/, '');
    if (rel.includes('..')) {
      res.writeHead(403);
      res.end('Forbidden');
      return;
    }
    const filePath = join(webDir, rel);
    const st = await stat(filePath);
    if (!st.isFile()) {
      res.writeHead(404);
      res.end('Not found');
      return;
    }
    const body = await readFile(filePath);
    res.writeHead(200, {
      'Content-Type': MIME[extname(filePath)] || 'application/octet-stream',
      'Cache-Control': 'no-store',
    });
    res.end(body);
  } catch {
    res.writeHead(404);
    res.end('Not found');
  }
});

const SMOKE_CLOCK_HOUR = '9.75';
const EXPECTED_FROZEN_HOUR = '9.7500';
const EXPECTED_FROZEN_SECS = '35100.0';
const EXPECTED_FROZEN_ARM_ANGLE = '0.2500';

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const { port } = server.address();
const url = `http://127.0.0.1:${port}/?smoke_clock=${SMOKE_CLOCK_HOUR}`;

async function waitRenderedAnimationFrames(page, count) {
  await page.evaluate(
    (n) =>
      new Promise((resolve) => {
        let rem = n;
        const step = (ts) => {
          rem -= 1;
          if (rem <= 0) {
            resolve(ts);
          } else {
            requestAnimationFrame(step);
          }
        };
        requestAnimationFrame(step);
      }),
    count
  );
}

const EXPECTED_TAB_MODE_LINES = [
  'first_light_3d: shading mode -> All PBR (Cook-Torrance GGX)',
  'first_light_3d: shading mode -> All StylizedBanded (ADR-0007)',
  'first_light_3d: shading mode -> Side-by-Side (Left=PBR, Right=StylizedBanded)',
];

const EXPECTED_SHADOW_MODES = [
  {
    label: '[first_light_3d] shadow_mode=One Cascade (3x3 PCF)',
    expectedPasses: 1,
    expectActive: true,
  },
  {
    label: '[first_light_3d] shadow_mode=Shadows Off',
    expectedPasses: 0,
    expectActive: false,
  },
  {
    label: '[first_light_3d] shadow_mode=Two Cascades (3x3 PCF)',
    expectedPasses: 2,
    expectActive: true,
  },
];

const EXPECTED_LAMP_BLOOM_MODES = [
  {
    label: '[first_light_3d] lamp_bloom_mode=Local Lamps Only (Bloom Off)',
    expectedScale: '1.00',
    expectedBloom: 'false',
  },
  {
    label: '[first_light_3d] lamp_bloom_mode=Local Lamps & Bloom Off',
    expectedScale: '0.00',
    expectedBloom: 'false',
  },
  {
    label: '[first_light_3d] lamp_bloom_mode=Local Lamps + Bloom On',
    expectedScale: '1.00',
    expectedBloom: 'true',
  },
];

const EXPECTED_FOG_MODES = [
  {
    label: '[first_light_3d] fog_mode=Morning Mist (fog_density=0.35)',
    expectedDensity: '0.35',
  },
  {
    label: '[first_light_3d] fog_mode=Dense Valley Fog (fog_density=0.80)',
    expectedDensity: '0.80',
  },
  {
    label: '[first_light_3d] fog_mode=Clear (fog_density=0.00)',
    expectedDensity: '0.00',
  },
];

const webglWarnPattern = /GL_INVALID|WebGL:\s*INVALID_|CONTEXT_LOST|WEBGL_lose_context|shader compile|link failed/i;

function attachWebgl2InitScript(page) {
  return page.addInitScript(() => {
    Object.defineProperty(navigator, 'gpu', {
      get: () => undefined,
      configurable: true,
    });
    window.addEventListener(
      'keydown',
      (ev) => {
        if (ev.key === 'Tab' || ev.code === 'Space') {
          ev.preventDefault();
        }
      },
      { capture: false }
    );
  });
}

let browser;
try {
  browser = await chromium.launch({
    headless: true,
    args: [
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-webgl',
      '--ignore-gpu-blocklist',
      '--disable-unsafe-webgpu',
      '--mute-audio',
    ],
  });
  const browserVersion = browser.version();
  console.log(
    `PLAYWRIGHT_PROVENANCE pkg=${playwrightPkg} version=${pwMeta.version} browser_version=${browserVersion}`
  );

  const context = await browser.newContext({
    viewport: { width: 960, height: 540 },
    deviceScaleFactor: 1,
  });
  const page = await context.newPage();
  await attachWebgl2InitScript(page);

  const consoleLogs = [];
  const tabModeLines = [];
  const shadowModeLines = [];
  const lampModeLines = [];
  const fogModeLines = [];
  const pauseLines = [];
  const errors = [];
  let readyLine = null;

  page.on('console', (msg) => {
    const text = msg.text();
    consoleLogs.push(`[${msg.type()}] ${text}`);
    if (msg.type() === 'error' || webglWarnPattern.test(text)) {
      errors.push(`console.${msg.type()}: ${text}`);
    }
    if (text.includes('[first_light_3d_ready]')) {
      readyLine = text;
    }
    if (text.includes('first_light_3d: shading mode ->')) {
      tabModeLines.push(text.trim());
    }
    if (text.includes('[first_light_3d] shadow_mode=')) {
      shadowModeLines.push(text.trim());
    }
    if (text.includes('[first_light_3d] lamp_bloom_mode=')) {
      lampModeLines.push(text.trim());
    }
    if (text.includes('[first_light_3d] fog_mode=')) {
      fogModeLines.push(text.trim());
    }
    if (text.includes('first_light_3d: clock paused =')) {
      pauseLines.push(text.trim());
    }
  });
  page.on('pageerror', (err) => {
    errors.push(`pageerror: ${err.stack || err.message || String(err)}`);
  });

  await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 30000 });

  const deadline = Date.now() + 25000;
  while (!readyLine && errors.length === 0 && Date.now() < deadline) {
    await page.waitForTimeout(100);
  }

  if (errors.length > 0) {
    console.error('WEBGL2_SMOKE_ERRORS:\n' + errors.join('\n'));
    console.error('CONSOLE_TRANSCRIPT:\n' + consoleLogs.join('\n'));
    process.exit(1);
  }
  if (!readyLine) {
    console.error('Timed out waiting for [first_light_3d_ready]. Transcript:\n' + consoleLogs.join('\n'));
    process.exit(1);
  }

  console.log(`WEBGL2_READY_LOG=${readyLine}`);
  if (!readyLine.includes('backend=Some(Gl)') || !readyLine.includes('sky_drawn=true')) {
    console.error(`Expected WebGL2 Backend::Gl with sky_drawn=true, got: ${readyLine}`);
    process.exit(1);
  }
  const readyStats = readyLine.match(
    /local_lights=(\d+)\s+shadow_passes=(\d+)\s+shadow_draws=(\d+)\s+atlas_bytes=(\d+)\s+bloom_levels=(\d+)/
  );
  if (
    !readyStats ||
    Number(readyStats[1]) !== 5 ||
    Number(readyStats[2]) !== 2 ||
    Number(readyStats[3]) <= 0 ||
    Number(readyStats[4]) <= 0 ||
    Number(readyStats[5]) <= 0
  ) {
    console.error(
      `Expected startup M5 local_lights=5, shadow_passes=2, shadow_draws>0, atlas_bytes>0, bloom_levels>0; got: ${readyLine}`
    );
    process.exit(1);
  }
  const subMatch = readyLine.match(/submeshes=(\d+)/);
  const subCount = subMatch ? Number(subMatch[1]) : 0;
  if (subCount < 10) {
    console.error(`Expected >= 10 drawn 3D submeshes in WebGL2, got ${subCount}`);
    process.exit(1);
  }

  await page.evaluate(() => {
    const c = document.querySelector('canvas');
    if (c) {
      if (!c.hasAttribute('tabindex')) c.setAttribute('tabindex', '0');
      c.focus();
    }
  });
  await page.click('canvas');

  for (let press = 0; press < EXPECTED_TAB_MODE_LINES.length; press += 1) {
    const prevCount = tabModeLines.length;
    await page.keyboard.press('Tab');
    const modeDeadline = Date.now() + 5000;
    while (tabModeLines.length <= prevCount && errors.length === 0 && Date.now() < modeDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const expectedSub = EXPECTED_TAB_MODE_LINES[press];
    const observed = tabModeLines[press] || '<missing>';
    console.log(`WEBGL2_TAB_MODE_${press + 1}=${observed}`);
    if (!observed.includes(expectedSub)) {
      console.error(
        `Expected Tab press ${press + 1} to log "${expectedSub}", got "${observed}".\nCONSOLE_TRANSCRIPT:\n` +
          consoleLogs.join('\n')
      );
      process.exit(1);
    }
  }

  // Pause the diurnal sun clock (`Space`), snapping via `?smoke_clock=9.75` (`35100.0` s, `arm_angle = 0.2500`):
  {
    const prevPauses = pauseLines.length;
    await page.keyboard.press('Space');
    const pauseDeadline = Date.now() + 5000;
    while (pauseLines.length <= prevPauses && errors.length === 0 && Date.now() < pauseDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const pauseLine = pauseLines[pauseLines.length - 1] || '<missing>';
    console.log(`WEBGL2_CLOCK_PAUSE=${pauseLine}`);
    if (
      !pauseLine.includes('clock paused = true') ||
      !pauseLine.includes(`frozen_hour = ${EXPECTED_FROZEN_HOUR}`) ||
      !pauseLine.includes(`frozen_secs = ${EXPECTED_FROZEN_SECS}`) ||
      !pauseLine.includes(`arm_angle = ${EXPECTED_FROZEN_ARM_ANGLE}`)
    ) {
      console.error(
        `Expected Space to snap & pause clock at frozen_hour = ${EXPECTED_FROZEN_HOUR}, frozen_secs = ${EXPECTED_FROZEN_SECS}, arm_angle = ${EXPECTED_FROZEN_ARM_ANGLE}; got: ${pauseLine}`
      );
      process.exit(1);
    }
  }

  let shadowsOffPng = null;
  for (let press = 0; press < EXPECTED_SHADOW_MODES.length; press += 1) {
    const spec = EXPECTED_SHADOW_MODES[press];
    const prevCount = shadowModeLines.length;
    await page.keyboard.press('KeyC');
    const shadowDeadline = Date.now() + 5000;
    while (shadowModeLines.length <= prevCount && errors.length === 0 && Date.now() < shadowDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const observed = shadowModeLines[press] || '<missing>';
    console.log(`WEBGL2_SHADOW_MODE_${press + 1}=${observed}`);
    if (!observed.includes(spec.label)) {
      console.error(
        `Expected KeyC press ${press + 1} to log "${spec.label}", got "${observed}".\nCONSOLE_TRANSCRIPT:\n` +
          consoleLogs.join('\n')
      );
      process.exit(1);
    }
    const m = observed.match(/shadow_passes=(\d+)\s+shadow_draws=(\d+)\s+atlas_bytes=(\d+)/);
    if (!m) {
      console.error(`Missing live RenderStats3d counters in "${observed}"`);
      process.exit(1);
    }
    const passes = Number(m[1]);
    const draws = Number(m[2]);
    const atlasBytes = Number(m[3]);
    if (passes !== spec.expectedPasses) {
      console.error(`Expected shadow_passes=${spec.expectedPasses} for "${spec.label}", got ${passes}`);
      process.exit(1);
    }
    if (spec.expectActive) {
      if (!(draws > 0 && atlasBytes > 0)) {
        console.error(`Expected shadow_draws>0 && atlas_bytes>0 for "${spec.label}", got draws=${draws} bytes=${atlasBytes}`);
        process.exit(1);
      }
    } else {
      if (!(draws === 0 && atlasBytes === 0)) {
        console.error(`Expected shadow_draws==0 && atlas_bytes==0 for Shadows Off, got draws=${draws} bytes=${atlasBytes}`);
        process.exit(1);
      }
      shadowsOffPng = await page.screenshot({ type: 'png' });
    }
  }

  // Exercise all 3 `KeyL` local-lamp & `PostBloom` modes, verifying `post_lights_drawn=0` and capturing
  // intermediate `Lamps Only (Bloom Off)` and `Lamps & Bloom Off` frames!
  let lampsOnlyBloomOffPng = null;
  let lampsAndBloomOffPng = null;
  for (let press = 0; press < EXPECTED_LAMP_BLOOM_MODES.length; press += 1) {
    const spec = EXPECTED_LAMP_BLOOM_MODES[press];
    const prevCount = lampModeLines.length;
    await page.keyboard.press('KeyL');
    const lampDeadline = Date.now() + 5000;
    while (lampModeLines.length <= prevCount && errors.length === 0 && Date.now() < lampDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const observed = lampModeLines[press] || '<missing>';
    console.log(`WEBGL2_LAMP_BLOOM_MODE_${press + 1}=${observed}`);
    if (
      !observed.includes(spec.label) ||
      !observed.includes('local_lights=5') ||
      !observed.includes(`lamp_scale=${spec.expectedScale}`) ||
      !observed.includes(`bloom_active=${spec.expectedBloom}`) ||
      !observed.includes('post_lights_drawn=0')
    ) {
      console.error(
        `Expected KeyL press ${press + 1} to match "${spec.label}" (local_lights=5, lamp_scale=${spec.expectedScale}, bloom_active=${spec.expectedBloom}, post_lights_drawn=0), got "${observed}"`
      );
      process.exit(1);
    }
    if (press === 0) {
      lampsOnlyBloomOffPng = await page.screenshot({ type: 'png' });
    } else if (press === 1) {
      lampsAndBloomOffPng = await page.screenshot({ type: 'png' });
    }
  }

  // Exercise all 3 `KeyF` `Environment` weather height-fog modes (`Morning Mist` -> `Dense Valley Fog` -> `Clear`),
  // verifying `sky_drawn=true`, `post_fog_active=false` (`PostResolve` 2D fog disabled!), and capturing `Dense Valley Fog`!
  let denseValleyFogPng = null;
  for (let press = 0; press < EXPECTED_FOG_MODES.length; press += 1) {
    const spec = EXPECTED_FOG_MODES[press];
    const prevCount = fogModeLines.length;
    await page.keyboard.press('KeyF');
    const fogDeadline = Date.now() + 5000;
    while (fogModeLines.length <= prevCount && errors.length === 0 && Date.now() < fogDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const observed = fogModeLines[press] || '<missing>';
    console.log(`WEBGL2_FOG_MODE_${press + 1}=${observed}`);
    if (
      !observed.includes(spec.label) ||
      !observed.includes(`fog_density=${spec.expectedDensity}`) ||
      !observed.includes('sky_drawn=true') ||
      !observed.includes('post_fog_active=false')
    ) {
      console.error(
        `Expected KeyF press ${press + 1} to match "${spec.label}" (fog_density=${spec.expectedDensity}, sky_drawn=true, post_fog_active=false), got "${observed}"`
      );
      process.exit(1);
    }
    if (press === 1) {
      denseValleyFogPng = await page.screenshot({ type: 'png' });
    }
  }

  if (errors.length > 0) {
    console.error('WEBGL2_POST_INPUT_ERRORS:\n' + errors.join('\n'));
    console.error('CONSOLE_TRANSCRIPT:\n' + consoleLogs.join('\n'));
    process.exit(1);
  }

  const canvasInfo = await page.evaluate(() => {
    const c = document.querySelector('canvas');
    if (!c) return null;
    return { width: c.width, height: c.height };
  });
  if (!canvasInfo || canvasInfo.width < 320 || canvasInfo.height < 180) {
    console.error('Invalid WebGL2 canvas dimensions:', canvasInfo);
    process.exit(1);
  }

  await waitRenderedAnimationFrames(page, 3);
  await page.screenshot({ path: screenshotOut });
  const pngBytes = await readFile(screenshotOut);
  if (pngBytes.length < 2500 || !shadowsOffPng || !lampsOnlyBloomOffPng || !lampsAndBloomOffPng || !denseValleyFogPng) {
    console.error(`WebGL2 screenshot suspiciously small (${pngBytes.length} B) or missing intermediate mode frames`);
    process.exit(1);
  }

  // 1) Decode `Shadows Off` vs `Two Cascades (3x3 PCF)` 960x540 PNGs and assert cast-shadow drops:
  const decOff = decodePngRgba8(shadowsOffPng);
  const decOn = decodePngRgba8(pngBytes);
  const litOff = patchLinearLuma(decOff, 480, 462, 3);
  const litOn = patchLinearLuma(decOn, 480, 462, 3);
  const rightShadowOff = patchLinearLuma(decOff, 544, 360, 3);
  const rightShadowOn = patchLinearLuma(decOn, 544, 360, 3);
  const leftShadowOff = patchLinearLuma(decOff, 224, 280, 3);
  const leftShadowOn = patchLinearLuma(decOn, 224, 280, 3);

  const litVsRightDrop = litOn - rightShadowOn;
  const offVsOnRightDrop = rightShadowOff - rightShadowOn;
  const litVsLeftDrop = litOn - leftShadowOn;
  const offVsOnLeftDrop = leftShadowOff - leftShadowOn;
  console.log(
    `WEBGL2_PIXEL_SHADOW_VERIFY lit_off=${litOff.toFixed(4)} lit_2c=${litOn.toFixed(4)} ` +
      `right_off=${rightShadowOff.toFixed(4)} right_2c=${rightShadowOn.toFixed(4)} ` +
      `left_off=${leftShadowOff.toFixed(4)} left_2c=${leftShadowOn.toFixed(4)} ` +
      `drop_lit_vs_right=${litVsRightDrop.toFixed(4)} drop_off_vs_2c_right=${offVsOnRightDrop.toFixed(4)} ` +
      `drop_lit_vs_left=${litVsLeftDrop.toFixed(4)} drop_off_vs_2c_left=${offVsOnLeftDrop.toFixed(4)}`
  );

  if (Math.abs(litOff - litOn) > 0.03) {
    console.error(`Unoccluded lit courtyard probe shifted unexpectedly between Shadows Off (${litOff}) and Two Cascades (${litOn})`);
    process.exit(1);
  }
  if (!(litVsRightDrop >= 0.08 && offVsOnRightDrop >= 0.08 && litVsLeftDrop >= 0.08 && offVsOnLeftDrop >= 0.08)) {
    console.error(
      `WebGL2 cast-shadow luma drop below 0.08 threshold: right=(${litVsRightDrop.toFixed(4)}, ${offVsOnRightDrop.toFixed(4)}) left=(${litVsLeftDrop.toFixed(4)}, ${offVsOnLeftDrop.toFixed(4)})`
    );
    process.exit(1);
  }

  // 2) Decode `KeyL` mode frames and assert local-lamp floor illumination (`g=1` vs `g=0`) AND
  //    Kawase `PostBloom` halo brightening around the central emissive beacon (`(456, 104)` & `(504, 104)`):
  const decLampsOnly = decodePngRgba8(lampsOnlyBloomOffPng);
  const decLampsOff = decodePngRgba8(lampsAndBloomOffPng);

  const leftPoolOn = patchLinearLuma(decLampsOnly, 162, 462, 3);
  const leftPoolOff = patchLinearLuma(decLampsOff, 162, 462, 3);
  const rightPoolOn = patchLinearLuma(decLampsOnly, 798, 462, 3);
  const rightPoolOff = patchLinearLuma(decLampsOff, 798, 462, 3);
  const spotPoolOn = patchLinearLuma(decLampsOnly, 480, 362, 3);
  const spotPoolOff = patchLinearLuma(decLampsOff, 480, 362, 3);

  const haloLeftBloomOn = patchLinearLuma(decOn, 460, 104, 2);
  const haloLeftBloomOff = patchLinearLuma(decLampsOnly, 460, 104, 2);
  const haloRightBloomOn = patchLinearLuma(decOn, 500, 104, 2);
  const haloRightBloomOff = patchLinearLuma(decLampsOnly, 500, 104, 2);

  const leftLampGain = leftPoolOn - leftPoolOff;
  const rightLampGain = rightPoolOn - rightPoolOff;
  const spotLampGain = spotPoolOn - spotPoolOff;
  const bloomHaloGain = 0.5 * ((haloLeftBloomOn - haloLeftBloomOff) + (haloRightBloomOn - haloRightBloomOff));

  console.log(
    `WEBGL2_PIXEL_M5_LAMP_BLOOM_VERIFY left_lamp_gain=${leftLampGain.toFixed(4)} ` +
      `right_lamp_gain=${rightLampGain.toFixed(4)} spot_lamp_gain=${spotLampGain.toFixed(4)} ` +
      `bloom_halo_gain=${bloomHaloGain.toFixed(4)} (halo_on=${haloLeftBloomOn.toFixed(4)},${haloRightBloomOn.toFixed(4)} ` +
      `halo_off=${haloLeftBloomOff.toFixed(4)},${haloRightBloomOff.toFixed(4)})`
  );

  if (!(leftLampGain >= 0.03 && rightLampGain >= 0.03 && spotLampGain >= 0.02)) {
    console.error(
      `WebGL2 M5 local-lamp illumination gain below threshold: left=${leftLampGain.toFixed(4)} right=${rightLampGain.toFixed(4)} spot=${spotLampGain.toFixed(4)}`
    );
    process.exit(1);
  }
  if (!(bloomHaloGain >= 0.006)) {
    console.error(`WebGL2 M5 emissive PostBloom halo gain below 0.006 linear threshold: ${bloomHaloGain.toFixed(4)}`);
    process.exit(1);
  }

  // 2b) Milestone M6 procedural sky-dome gradient & `Dense Valley Fog` distant-vs-foreground depth/height fog shift:
  const decDenseFog = decodePngRgba8(denseValleyFogPng);
  const skyZenithLuma = 0.5 * (patchLinearLuma(decOn, 150, 20, 2) + patchLinearLuma(decOn, 810, 20, 2));
  const skyHorizonLuma = 0.5 * (patchLinearLuma(decOn, 60, 204, 2) + patchLinearLuma(decOn, 900, 204, 2));
  const skyGradientDelta = Math.abs(skyZenithLuma - skyHorizonLuma);

  // Distant valley monoliths (`(-4.6, 1.65, -13.5)` -> `(318, 84)` and `(+4.6, 1.65, -13.5)` -> `(642, 84)`)
  // vs foreground courtyard plaza (`(480, 462)`):
  const distClearLuma = 0.5 * (patchLinearLuma(decOn, 318, 84, 2) + patchLinearLuma(decOn, 642, 84, 2));
  const distFogLuma = 0.5 * (patchLinearLuma(decDenseFog, 318, 84, 2) + patchLinearLuma(decDenseFog, 642, 84, 2));
  const nearClearLuma = patchLinearLuma(decOn, 480, 462, 3);
  const nearFogLuma = patchLinearLuma(decDenseFog, 480, 462, 3);
  const distantFogLift = distFogLuma - distClearLuma;
  const nearFogShift = Math.abs(nearFogLuma - nearClearLuma);

  console.log(
    `WEBGL2_PIXEL_M6_SKY_FOG_VERIFY sky_zenith=${skyZenithLuma.toFixed(4)} sky_horizon=${skyHorizonLuma.toFixed(4)} ` +
      `sky_grad_delta=${skyGradientDelta.toFixed(4)} dist_clear=${distClearLuma.toFixed(4)} ` +
      `dist_fog=${distFogLuma.toFixed(4)} dist_fog_lift=${distantFogLift.toFixed(4)} near_fog_shift=${nearFogShift.toFixed(4)}`
  );

  if (!(skyZenithLuma > 0.04 && skyGradientDelta >= 0.012)) {
    console.error(
      `WebGL2 M6 procedural sky-dome gradient too flat: zenith=${skyZenithLuma.toFixed(4)} horizon=${skyHorizonLuma.toFixed(4)} delta=${skyGradientDelta.toFixed(4)}`
    );
    process.exit(1);
  }
  if (!(distantFogLift >= 0.05 && distantFogLift > nearFogShift + 0.025)) {
    console.error(
      `WebGL2 M6 Dense Valley Fog distant-vs-foreground height-fog shift insufficient: dist_lift=${distantFogLift.toFixed(4)} near_shift=${nearFogShift.toFixed(4)}`
    );
    process.exit(1);
  }

  const pngSha256 = createHash('sha256').update(pngBytes).digest('hex');

  // 3) Second independent fresh page load (`/?smoke_clock=9.75` + `Space` freeze) MUST match
  //    Load 1's post-cycle screenshot `SHA-256` bit-for-bit (`2x` load determinism pin)!
  const page2 = await context.newPage();
  await attachWebgl2InitScript(page2);
  let ready2 = null;
  const pause2 = [];
  page2.on('console', (msg) => {
    const text = msg.text();
    if (msg.type() === 'error' || webglWarnPattern.test(text)) {
      errors.push(`load2.console.${msg.type()}: ${text}`);
    }
    if (text.includes('[first_light_3d_ready]')) ready2 = text;
    if (text.includes('first_light_3d: clock paused =')) pause2.push(text.trim());
  });
  page2.on('pageerror', (err) => {
    errors.push(`load2.pageerror: ${err.stack || err.message || String(err)}`);
  });
  await page2.goto(url, { waitUntil: 'domcontentloaded', timeout: 30000 });
  const dl2 = Date.now() + 25000;
  while (!ready2 && errors.length === 0 && Date.now() < dl2) {
    await page2.waitForTimeout(100);
  }
  if (!ready2 || errors.length > 0) {
    console.error('Load 2 failed to reach [first_light_3d_ready]:', errors);
    process.exit(1);
  }
  await page2.evaluate(() => {
    const c = document.querySelector('canvas');
    if (c) {
      if (!c.hasAttribute('tabindex')) c.setAttribute('tabindex', '0');
      c.focus();
    }
  });
  await page2.click('canvas');
  await page2.keyboard.press('Space');
  const pdl2 = Date.now() + 5000;
  while (pause2.length === 0 && errors.length === 0 && Date.now() < pdl2) {
    await waitRenderedAnimationFrames(page2, 1);
  }
  await waitRenderedAnimationFrames(page2, 3);
  const png2Bytes = await page2.screenshot({ type: 'png' });
  const png2Sha256 = createHash('sha256').update(png2Bytes).digest('hex');
  console.log(`WEBGL2_2X_LOAD_SHA256 load1=${pngSha256} load2=${png2Sha256} MATCH=${pngSha256 === png2Sha256 ? 1 : 0}`);
  if (pngSha256 !== png2Sha256) {
    console.error(`WebGL2 2x fresh-load SHA-256 mismatch: load1=${pngSha256} != load2=${png2Sha256}`);
    process.exit(1);
  }
  await page2.close();

  console.log(
    `WEBGL2_SMOKE_PASS=1 BROWSER_VERSION=${browserVersion} TAB_MODES=${tabModeLines.length} SHADOW_MODES=${shadowModeLines.length} LAMP_MODES=${lampModeLines.length} FOG_MODES=${fogModeLines.length} CANVAS=${canvasInfo.width}x${canvasInfo.height} SUBMESHES=${subCount} SCREENSHOT=${screenshotOut} BYTES=${pngBytes.length} SHA256=${pngSha256}`
  );
} finally {
  if (browser) await browser.close();
  server.close();
}
