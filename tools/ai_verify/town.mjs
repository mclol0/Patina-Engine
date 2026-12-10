// Verify clicks on the actual presented game canvas for each browser backend.
// PATINA_PLAYWRIGHT_ROOT points at a package.json with playwright installed.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const {chromium} = require('playwright');
const [bundle, backend] = process.argv.slice(2);
assert.ok(bundle && ['webgpu', 'webgl2'].includes(backend), 'supply bundle and webgpu or webgl2');
const args = backend === 'webgl2' ? ['--disable-features=WebGPU', '--disable-webgpu', '--enable-webgl'] : [];
if (process.env.PATINA_SOFTWARE_GPU === '1') {
    if (backend === 'webgpu') {
        args.push('--enable-unsafe-webgpu', '--enable-unsafe-swiftshader', '--use-angle=vulkan', '--use-vulkan=swiftshader', '--enable-features=Vulkan', '--disable-vulkan-surface');
    } else {
        args.push('--use-angle=swiftshader', '--enable-unsafe-swiftshader');
    }
}
const origin = 'http://127.0.0.1:7315';
const files = new Map(Object.entries({
    '/': 'text/html', '/town_day.js': 'text/javascript', '/town_day_bg.wasm': 'application/wasm',
    '/manifest.webmanifest': 'application/manifest+json', '/icon-192.png': 'image/png', '/icon-512.png': 'image/png',
}));
const browser = await chromium.launch({args});
try {
    const page = await browser.newPage({viewport:{width:1060,height:584}});
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    page.on('console', m => {if (/GL_INVALID|shader compilation failed|uncaptured GPU error/i.test(m.text())) errors.push(m.text());});
    if (backend === 'webgl2') await page.addInitScript(() => Object.defineProperty(navigator, 'gpu', {value:undefined}));
    await page.route(origin+'/**', async route => {
        const path = new URL(route.request().url()).pathname;
        if (!files.has(path)) return route.fulfill({status:404});
        return route.fulfill({contentType:files.get(path),body:await readFile(resolve(bundle,path==='/'?'index.html':path.slice(1)))});
    });
    await page.goto(origin);
    const canvas = page.locator('canvas');
    await canvas.waitFor();
    // Read the rendered heading, independently of the simulation's private state.
    async function expectActor(role, expected) {
        const deadline = Date.now()+30_000;
        while (Date.now()<deadline && !errors.length) {
            const png = await canvas.screenshot();
            const count = await page.evaluate(async ({base64,expected})=>{
                const bitmap = await createImageBitmap(await (await fetch('data:image/png;base64,'+base64)).blob());
                const sheet = new OffscreenCanvas(530,292), ctx = sheet.getContext('2d');
                ctx.imageSmoothingEnabled=false;
                ctx.drawImage(bitmap,0,0,530,292);
                bitmap.close();
                const pixels=ctx.getImageData(330,20,110,22).data;
                let matches=0;
                for(let i=0;i<pixels.length;i+=4) {
                    if(expected.every((v,k)=>Math.abs(v-pixels[i+k])<=2)) matches++;
                }
                return matches;
            },{base64:png.toString('base64'),expected});
            if(count>30) {
                if(process.env.PATINA_BROWSER_ARTIFACTS) {
                    await mkdir(process.env.PATINA_BROWSER_ARTIFACTS,{recursive:true});
                    await writeFile(resolve(process.env.PATINA_BROWSER_ARTIFACTS,backend+'-'+role+'.png'),png);
                }
                return;
            }
            await page.waitForTimeout(100);
        }
        throw Error('Missing '+role+' title: '+errors.join('\n'));
    }
    const teal = [113,204,184], amber = [241,175,98];
    await expectActor('resident',amber);
    const adapter = await canvas.evaluate((node,backend)=>{
        if(backend === 'webgpu') {
            const configuration=node.getContext('webgpu')?.getConfiguration();
            if(!configuration) throw Error('WebGPU device missing');
            return configuration.device.adapterInfo.description || configuration.device.adapterInfo.architecture;
        }
        const gl=node.getContext('webgl2'), ext=gl?.getExtension('WEBGL_debug_renderer_info');
        if(!gl || navigator.gpu) throw Error('WebGL2 fallback missing');
        return ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):gl.getParameter(gl.RENDERER);
    },backend);
    await canvas.click({position:{x:20,y:20}});
    await page.keyboard.press('Space',{delay:100});
    await page.keyboard.press('r',{delay:100});
    // Paused tick one. Select the guard in the lane and the resident beside the house.
    await canvas.click({position:{x:160,y:316},delay:120});
    await expectActor('guard',teal);
    await canvas.click({position:{x:96,y:220},delay:120});
    await expectActor('resident-again',amber);
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter,actors:['resident','guard','resident']}));
} finally {await browser.close();}
