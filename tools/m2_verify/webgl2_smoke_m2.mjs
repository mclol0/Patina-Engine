// Headless Chromium WebGL2 runtime smoke test for Patina Phase 2 3D M2/M3 (`first_light_3d`).
// Serves the wasm-bindgen web bundle on an ephemeral localhost port, forces WebGL2
// (disabling WebGPU so wgpu's WebGL2/glow backend + `#version 300 es` shaders execute in real
// Chromium), logs Playwright package provenance AND `browser.version()`, waits for
// `[first_light_3d_ready]`, asserts `backend=Some(Gl)` + `submeshes >= 10` + `0` console/page/WebGL
// errors or `GL_INVALID` warnings, focuses the canvas and exercises all 3 `Tab` shading-mode
// transitions while requiring all three `first_light_3d: shading mode -> ...` console lines and
// real post-input `requestAnimationFrame` rendered frames, and prints the saved PNG's SHA-256.

import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join } from 'node:path';
import { createRequire } from 'node:module';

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

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const { port } = server.address();
const url = `http://127.0.0.1:${port}/`;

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

const EXPECTED_SHADOW_MODE_LINES = [
  '[first_light_3d] shadow_mode=One Cascade (3x3 PCF)',
  '[first_light_3d] shadow_mode=Shadows Off',
  '[first_light_3d] shadow_mode=Two Cascades (3x3 PCF)',
];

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

  // Explicitly mask `navigator.gpu` before any module executes so `wgpu` unconditionally takes the
  // WebGL2 (`Backend::Gl` / `glow`) browser codepath (`ADR-0010` §4.3 & §6), and prevent browser
  // default focus-traversal on `Tab` from blurring the Winit canvas during the 3-mode cycle.
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'gpu', {
      get: () => undefined,
      configurable: true,
    });
    window.addEventListener(
      'keydown',
      (ev) => {
        if (ev.key === 'Tab') {
          ev.preventDefault();
        }
      },
      { capture: false }
    );
  });

  const consoleLogs = [];
  const tabModeLines = [];
  const shadowModeLines = [];
  const errors = [];
  let readyLine = null;
  const webglWarnPattern = /GL_INVALID|WebGL:\s*INVALID_|CONTEXT_LOST|WEBGL_lose_context|shader compile|link failed/i;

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
  if (!readyLine.includes('backend=Some(Gl)')) {
    console.error(`Expected WebGL2 Backend::Gl, got: ${readyLine}`);
    process.exit(1);
  }
  if (!readyLine.includes('shadow_passes=2')) {
    console.error(`Expected M4 2-cascade shadow prepass active on startup (shadow_passes=2), got: ${readyLine}`);
    process.exit(1);
  }
  const subMatch = readyLine.match(/submeshes=(\d+)/);
  const subCount = subMatch ? Number(subMatch[1]) : 0;
  if (subCount < 10) {
    console.error(`Expected >= 10 drawn 3D submeshes in WebGL2, got ${subCount}`);
    process.exit(1);
  }

  // Focus the Winit canvas explicitly, then exercise all 3 `Tab` shading-mode switches
  // (`Side-by-Side` -> `All PBR` -> `All StylizedBanded` -> `Side-by-Side`), awaiting 3 rendered
  // `requestAnimationFrame` frames after each press and verifying each expected mode console line!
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

  for (let press = 0; press < EXPECTED_SHADOW_MODE_LINES.length; press += 1) {
    const prevCount = shadowModeLines.length;
    await page.keyboard.press('KeyC');
    const shadowDeadline = Date.now() + 5000;
    while (shadowModeLines.length <= prevCount && errors.length === 0 && Date.now() < shadowDeadline) {
      await waitRenderedAnimationFrames(page, 1);
    }
    await waitRenderedAnimationFrames(page, 3);
    const expectedSub = EXPECTED_SHADOW_MODE_LINES[press];
    const observed = shadowModeLines[press] || '<missing>';
    console.log(`WEBGL2_SHADOW_MODE_${press + 1}=${observed}`);
    if (!observed.includes(expectedSub)) {
      console.error(
        `Expected KeyC press ${press + 1} to log "${expectedSub}", got "${observed}".\nCONSOLE_TRANSCRIPT:\n` +
          consoleLogs.join('\n')
      );
      process.exit(1);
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

  await page.screenshot({ path: screenshotOut });
  const pngBytes = await readFile(screenshotOut);
  if (pngBytes.length < 2500) {
    console.error(`WebGL2 screenshot suspiciously small (${pngBytes.length} B) — possible blank canvas`);
    process.exit(1);
  }
  const pngSha256 = createHash('sha256').update(pngBytes).digest('hex');
  console.log(
    `WEBGL2_SMOKE_PASS=1 BROWSER_VERSION=${browserVersion} TAB_MODES=${tabModeLines.length} SHADOW_MODES=${shadowModeLines.length} CANVAS=${canvasInfo.width}x${canvasInfo.height} SUBMESHES=${subCount} SCREENSHOT=${screenshotOut} BYTES=${pngBytes.length} SHA256=${pngSha256}`
  );
} finally {
  if (browser) await browser.close();
  server.close();
}
