// Build with `cargo xtask web-build --example oblique_world2d`. Set PATINA_PLAYWRIGHT_ROOT
// to an installed Playwright package root. Select webgpu or webgl2 as the second argument.
import assert from 'node:assert/strict';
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
const args = backend === 'webgl2' ? ['--disable-features=WebGPU', '--disable-webgpu', '--enable-webgl'] : [];
// On Linux headless, Dawn and the compositor both need Vulkan to capture the presented image.
if (software && backend === 'webgpu') args.push('--enable-unsafe-webgpu', '--enable-unsafe-swiftshader', '--use-angle=vulkan', '--use-vulkan=swiftshader', '--enable-features=Vulkan', '--disable-vulkan-surface');
if (software && backend === 'webgl2') args.push('--use-angle=swiftshader', '--enable-unsafe-swiftshader');
const origin = 'http://127.0.0.1:7315';
const files = new Map(Object.entries({
    '/':'text/html', '/oblique_world2d.js':'text/javascript', '/oblique_world2d_bg.wasm':'application/wasm',
    '/manifest.webmanifest':'application/manifest+json', '/icon-192.png':'image/png', '/icon-512.png':'image/png',
}));
const points = [[9,13],[20,13],[23,13],[18,12],[19,22],[4,4]];
const browser = await chromium.launch({args});
try {
    const page = await browser.newPage({viewport:{width:256, height:256}});
    // Simulate a browser without WebGPU for the fallback run. The primary run uses the browser API unmodified.
    if (backend === 'webgl2') await page.addInitScript(() => Object.defineProperty(navigator, 'gpu', {value:undefined}));
    const errors = [], frames = [];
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

    async function sample(key, tier, maps, graded) {
        const wanted = `backend=Some(${expected}) tier=${tier} maps=${maps} graded=${graded}`;
        const deadline = Date.now() + 30_000;
        while (!frames.some(line => line.includes(wanted))) {
            if (errors.length || Date.now() >= deadline || frames.some(line => !line.includes(`backend=Some(${expected})`))) {
                throw new Error(`Expected ${wanted}\n${[...errors,...frames].join('\n')}`);
            }
            await page.keyboard.press(key);
            await page.waitForTimeout(100);
        }
        // Wait for the real canvas to present. Screenshot pixels include surface-format conversion and scaling.
        await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
        const screenshot = await canvas.screenshot();
        if (artifacts) await writeFile(resolve(artifacts, `${backend}-${tier}${graded ? '-graded' : ''}.png`), screenshot);
        return page.evaluate(async ({png, points}) => {
            const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
            const surface = new OffscreenCanvas(image.width, image.height);
            const ctx = surface.getContext('2d', {willReadFrequently:true});
            ctx.drawImage(image, 0, 0);
            image.close();
            return points.map(([x,y]) => Array.from(ctx.getImageData((x+0.5)*surface.width/32, (y+0.5)*surface.height/32, 1, 1).data));
        }, {png:screenshot.toString('base64'), points});
    }
    const raw = await sample('1', 'Off', 0, false);
    const reference = [[248,100,0,255],[240,200,0,255],[128,0,120,255],[100,70,75,255],[0,50,0,255],[0,50,0,255]];
    for (const [i,pixel] of reference.entries()) {
        assert.ok(raw[i].every((v,k) => Math.abs(v-pixel[k]) <= 1), `raw ${points[i]} read ${raw[i]}, expected ${pixel}`);
    }
    const lit = await sample('2', 'Lit', 1, false);
    assert.deepEqual(lit[1], raw[1], 'reference illumination preserves exposed surface color');
    assert.deepEqual(lit[3], raw[3], 'alpha and additive particles compose over the ramp');
    assert.deepEqual(lit[4], [0,0,0,255], 'ramp occludes the ground beneath it');
    assert.deepEqual(lit[5], raw[5], 'exposed ground keeps its reference color');
    const graded = await sample('3', 'Lit', 1, true);
    assert.ok(graded[1][0] > 0 && graded[1][1] > 0, 'lamp illuminates the ramp under the black environmental grade');
    assert.deepEqual(graded[3], [0,0,0,255], 'opaque particles replace underlying lamp contribution');
    assert.deepEqual(graded[5], [0,0,0,255], 'unlit ground takes the black grade');
    assert.deepEqual(errors, []);
    const adapter = await canvas.evaluate((node, backend) => {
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
    const result = JSON.stringify({chromium:browser.version(), backend:expected, adapter, points, raw, lit, graded});
    if (artifacts) await writeFile(resolve(artifacts, `${backend}.json`), result+'\n');
    console.log(result);
} finally { await browser.close(); }
