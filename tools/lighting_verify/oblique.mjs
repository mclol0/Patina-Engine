// Build with `cargo xtask web-build --example oblique_world2d`. Set PATINA_PLAYWRIGHT_ROOT
// to an installed Playwright package root. Select webgpu or webgl2 as the second argument.
import assert from 'node:assert/strict';
import {launchOptions, watchDevice, compositorInfo} from '../browser_verify/chromium.mjs';
import {awaitingPresentation} from './presentation.mjs';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const {chromium} = require('playwright');
const [bundle, backend = 'webgl2'] = process.argv.slice(2); // Retain the original fallback command.
assert.ok(bundle, 'supply the oblique_world2d web bundle directory');
assert.ok(['webgpu', 'webgl2'].includes(backend), 'backend must be webgpu or webgl2');
const expected = backend === 'webgpu' ? 'BrowserWebGpu' : 'Gl';
const software = process.env.PATINA_SOFTWARE_GPU === '1' || (backend === 'webgl2' && process.env.PATINA_SOFTWARE_GL === '1');
const artifacts = process.env.PATINA_BROWSER_ARTIFACTS;
if (artifacts) await mkdir(artifacts, {recursive:true});
const options = launchOptions(backend, software);
const origin = 'http://127.0.0.1:7315';
const files = new Map(Object.entries({
    '/':'text/html', '/oblique_world2d.js':'text/javascript', '/oblique_world2d_bg.wasm':'application/wasm',
    '/manifest.webmanifest':'application/manifest+json', '/icon-192.png':'image/png', '/icon-512.png':'image/png',
}));
const points = [[9,13],[20,13],[23,13],[18,12],[19,22],[4,4]];
const browser = await chromium.launch(options);
const evidence = {chromium: browser.version(), backend: expected, options, compositor:await compositorInfo(browser), modes: {}, frames: [], errors: []};
async function saveEvidence() {
    if (artifacts) await writeFile(resolve(artifacts, backend+'-presentation.json'), JSON.stringify(evidence, null, 2)+'\n');
}
try {
    const page = await browser.newPage({viewport:{width:256, height:256}});
    // Simulate a browser without WebGPU for the fallback run. The primary run uses the browser API unmodified.
    if (backend === 'webgl2') await page.addInitScript(() => Object.defineProperty(navigator, 'gpu', {value:undefined}));
    const {errors, frames} = evidence;
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', message => {
        const text = message.text();
        if (text.includes('[oblique_world2d]')) frames.push(text);
        if (message.type() === 'error' || /GL_INVALID|shader compilation failed|uncaptured GPU error/i.test(text)) errors.push(text);
    });
    await page.route(`${origin}/**`, async route => {
        const path = new URL(route.request().url()).pathname;
        if (!files.has(path)) return route.fulfill({status:404});
        await route.fulfill({contentType:files.get(path), body:await readFile(resolve(bundle,path === '/' ? 'index.html' : path.slice(1)))});
    });
    await page.goto(origin);
    if (backend === 'webgpu') assert.ok(await page.evaluate(() => !!navigator.gpu), 'WebGPU must exist in the browser');
    const canvas = page.locator('canvas');
    await canvas.click();

    const getAdapter = () => canvas.evaluate((node, backend) => {
        if (backend === 'webgpu') {
            const configuration = node.getContext('webgpu')?.getConfiguration();
            if (!configuration) throw new Error('rendered canvas has no configured WebGPU device');
            const {adapterInfo,limits} = configuration.device;
            return {surfaceFormat:configuration.format, vendor:adapterInfo.vendor, architecture:adapterInfo.architecture,
                    fallback:adapterInfo.isFallbackAdapter, maxTextureDimension2D:limits.maxTextureDimension2D};
        }
        if (navigator.gpu) throw new Error('WebGPU remained visible to the fallback process');
        const gl = node.getContext('webgl2');
        const ext = gl.getExtension('WEBGL_debug_renderer_info');
        return {renderer:ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER)};
    }, backend);

    async function sample(key, tier, maps, graded, previous = null) {
        const wanted = `backend=Some(${expected}) tier=${tier} maps=${maps} graded=${graded}`;
        const label = tier + (graded ? '-graded' : '');
        const state = {wanted, attempts: 0};
        evidence.modes[label] = state;
        const deadline = Date.now() + 30_000;
        while (!frames.some(line => line.includes(wanted))) {
            if (errors.length || Date.now() >= deadline || frames.some(line => !line.includes(`backend=Some(${expected})`))) {
                throw new Error(`Expected ${wanted}. ${[...errors,...frames].join(' ')}`);
            }
            await page.keyboard.press(key);
            await page.waitForTimeout(100);
        }
        evidence.adapter = await getAdapter();
        // Submission completes independently of compositor presentation. Wait for the
        // actual device queue, then sample screenshots until the compositor catches up.
        if (backend === 'webgpu') {
            await watchDevice(canvas);
            await canvas.evaluate(async node => {
                const config = node.getContext('webgpu')?.getConfiguration();
                if (!config) throw Error('WebGPU surface has no configured device');
                let timeout;
                try {
                    await Promise.race([
                        config.device.queue.onSubmittedWorkDone(),
                        new Promise((_, reject) => { timeout = setTimeout(() => reject(Error('WebGPU queue did not finish in 10 seconds')), 10_000); }),
                    ]);
                } finally { clearTimeout(timeout); }
            });
        }
        const since = Date.now();
        let screenshot;
        do {
            if (errors.length) throw Error(errors.join(' '));
            screenshot = await canvas.screenshot({timeout: 10_000});
            state.pixels = await page.evaluate(async ({png, points}) => {
                const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
                const surface = new OffscreenCanvas(image.width, image.height);
                const ctx = surface.getContext('2d', {willReadFrequently:true});
                ctx.drawImage(image, 0, 0);
                image.close();
                return points.map(([x,y]) => Array.from(ctx.getImageData((x+0.5)*surface.width/32, (y+0.5)*surface.height/32, 1, 1).data));
            }, {png:screenshot.toString('base64'), points});
            state.attempts++;
            state.elapsedMs = Date.now() - since;
            state.pending = awaitingPresentation(state.pixels, previous);
            if (!state.pending) {
                if (artifacts) await writeFile(resolve(artifacts, `${backend}-${label}.png`), screenshot);
                return state.pixels;
            }
            if (artifacts && state.attempts === 1) {
                await writeFile(resolve(artifacts, `${backend}-${label}-first-pending.png`), screenshot);
            }
            await page.waitForTimeout(80);
        } while (Date.now() - since < 30_000);
        if (artifacts) await writeFile(resolve(artifacts, `${backend}-${label}-timeout.png`), screenshot);
        throw Error(`${backend} ${label} did not present within 30 seconds (${state.pending}, ${state.attempts} captures). Pixels ${JSON.stringify(state.pixels)}. Adapter ${JSON.stringify(evidence.adapter)}`);
    }
    const raw = await sample('1', 'Off', 0, false);
    const reference = [[248,100,0,255],[240,200,0,255],[128,0,120,255],[100,70,75,255],[0,50,0,255],[0,50,0,255]];
    for (const [i,pixel] of reference.entries()) {
        assert.ok(raw[i].every((v,k) => Math.abs(v-pixel[k]) <= 1), `raw ${points[i]} read ${raw[i]}, expected ${pixel}`);
    }
    const lit = await sample('2', 'Lit', 1, false, raw);
    assert.deepEqual(lit[1], raw[1], 'reference illumination preserves exposed surface color');
    assert.deepEqual(lit[3], raw[3], 'alpha and additive particles compose over the ramp');
    assert.deepEqual(lit[4], [0,0,0,255], 'ramp occludes the ground beneath it');
    assert.deepEqual(lit[5], raw[5], 'exposed ground keeps its reference color');
    const graded = await sample('3', 'Lit', 1, true, lit);
    assert.ok(graded[1][0] > 0 && graded[1][1] > 0, 'lamp illuminates the ramp under the black environmental grade');
    assert.deepEqual(graded[3], [0,0,0,255], 'opaque particles replace underlying lamp contribution');
    assert.deepEqual(graded[5], [0,0,0,255], 'unlit ground takes the black grade');
    assert.deepEqual(errors, []);
    const adapter = await getAdapter();
    const result = JSON.stringify({chromium:browser.version(), backend:expected, adapter, points, raw, lit, graded});
    if (artifacts) await writeFile(resolve(artifacts, `${backend}.json`), result+'\n');
    console.log(result);
} catch (error) {
    evidence.failure = String(error);
    if (process.env.GITHUB_ACTIONS) {
        const escaped = String(error).replaceAll('%','%25').replaceAll('\r','%0D').replaceAll('\n','%0A');
        console.error(`::error title=World2d ${backend} presentation::${escaped}`);
    }
    throw error;
} finally {
    try { await saveEvidence(); } finally { await browser.close(); }
}
