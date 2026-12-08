// Headless Chromium WebGL2 runtime smoke test for Patina Phase 2 3D M2/M3 (`first_light_3d`).
// Serves the wasm-bindgen web bundle on an ephemeral localhost port, forces WebGL2
// (disabling WebGPU so wgpu's WebGL2/glow backend + `#version 300 es` shaders execute in real
// Chromium), logs Playwright package provenance, waits for `[first_light_3d_ready]`, asserts
// `backend=Some(Gl)` + `submeshes >= 10` + `0` console/page/WebGL errors or `GL_INVALID` warnings,
// awaits real post-input `requestAnimationFrame` rendered frames across all 3 `Tab` shading-mode
// switches, and prints the saved PNG's byte length and 64-hex `SHA-256`.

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

console.log(`PLAYWRIGHT_PROVENANCE pkg=${playwrightPkg} version=${pwMeta.version}`);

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
    const full = join(webDir, rel);
    const st = await stat(full);
    if (!st.isFile()) {
      res.writeHead(404);
      res.end('Not found');
      return;
    }
    const body = await readFile(full);
    res.writeHead(200, {
      'Content-Type': MIME[extname(full)] || 'application/octet-stream',
      'Cache-Control': 'no-store',
    });
    res.end(body);
  } catch (err) {
    res.writeHead(404);
    res.end(String(err));
  }
});

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const addr = server.address();
const url = `http://127.0.0.1:${addr.port}/`;

async function waitRenderedAnimationFrames(page, count) {
  return await page.evaluate(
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
  const context = await browser.newContext({
    viewport: { width: 960, height: 540 },
    deviceScaleFactor: 1,
  });
  const page = await context.newPage();

  // Explicitly mask `navigator.gpu` before any module executes so `wgpu` unconditionally takes the
  // WebGL2 (`Backend::Gl` / `glow`) browser codepath (`ADR-0010` §4.3 & §6).
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'gpu', {
      get: () => undefined,
      configurable: true,
    });
  });

  const consoleLogs = [];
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
  const subMatch = readyLine.match(/submeshes=(\d+)/);
  const subCount = subMatch ? Number(subMatch[1]) : 0;
  if (subCount < 10) {
    console.error(`Expected >= 10 drawn 3D submeshes in WebGL2, got ${subCount}`);
    process.exit(1);
  }

  // Exercise Tab shading toggle (`Side-by-Side` -> `All PBR` -> `All StylizedBanded` -> `Side-by-Side`)
  // and explicitly await 3 browser `requestAnimationFrame` render ticks after EACH press so WebGL2
  // executes real post-input frames across every shader branch before checking console/GL warnings.
  for (let press = 1; press <= 3; press += 1) {
    await page.keyboard.press('Tab');
    await waitRenderedAnimationFrames(page, 3);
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
    `WEBGL2_SMOKE_PASS=1 CANVAS=${canvasInfo.width}x${canvasInfo.height} SUBMESHES=${subCount} SCREENSHOT=${screenshotOut} BYTES=${pngBytes.length} SHA256=${pngSha256}`
  );
} finally {
  if (browser) await browser.close();
  server.close();
}
