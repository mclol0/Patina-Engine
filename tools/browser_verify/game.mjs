// Exercise a real exported SDK example in pinned Chromium, optionally through its software adapters.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';

export async function openGame(name, logicalSize, bundle, backend) {
    assert.ok(bundle && ['webgpu','webgl2'].includes(backend), 'supply web bundle and webgpu or webgl2');
    const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
    const {chromium} = require('playwright');
    const args = backend === 'webgl2' ? ['--disable-features=WebGPU','--disable-webgpu','--enable-webgl'] : [];
    if (process.env.PATINA_SOFTWARE_GPU === '1') {
        if (backend === 'webgpu') {
            args.push('--enable-unsafe-webgpu','--enable-unsafe-swiftshader','--use-angle=vulkan','--use-vulkan=swiftshader','--enable-features=Vulkan','--disable-vulkan-surface');
        } else {
            args.push('--use-angle=swiftshader','--enable-unsafe-swiftshader');
        }
    }
    const origin='http://127.0.0.1:7315';
    const files = new Map(Object.entries({
        '/':'text/html', ['/'+name+'.js']:'text/javascript', ['/'+name+'_bg.wasm']:'application/wasm',
        '/manifest.webmanifest':'application/manifest+json','/icon-192.png':'image/png','/icon-512.png':'image/png',
    }));
    const browser=await chromium.launch({args});
    try {
        const [width,height]=logicalSize;
        const page=await browser.newPage({viewport:{width:width*2,height:height*2}});
        const errors=[], logs=[];
        page.on('pageerror',e=>errors.push(e.message));
        page.on('console',m=>{logs.push(m.text());if(logs.length>256)logs.shift();if(/GL_INVALID|shader compilation failed|uncaptured GPU error/i.test(m.text())) errors.push(m.text());});
        if (backend==='webgl2') await page.addInitScript(()=>Object.defineProperty(navigator,'gpu',{value:undefined}));
        await page.route(origin+'/**',async route=>{
            const path=new URL(route.request().url()).pathname;
            if(!files.has(path))return route.fulfill({status:404});
            return route.fulfill({contentType:files.get(path),body:await readFile(resolve(bundle,path==='/'?'index.html':path.slice(1)))});
        });
        await page.goto(origin);
        const canvas=page.locator('canvas');
        await canvas.waitFor();
        const read = async (region, predicate, label) => {
            const deadline=Date.now()+30_000;
            let result;
            while (Date.now()<deadline && !errors.length) {
                const png=await canvas.screenshot();
                const pixels=await page.evaluate(async ({base64,region,width,height})=>{
                    const bitmap=await createImageBitmap(await (await fetch('data:image/png;base64,'+base64)).blob());
                    const ctx=new OffscreenCanvas(width,height).getContext('2d');
                    ctx.imageSmoothingEnabled=false;
                    ctx.drawImage(bitmap,0,0,width,height);
                    bitmap.close();
                    return Array.from(ctx.getImageData(...region).data);
                }, {base64:png.toString('base64'),region,width,height});
                result=predicate(pixels);
                if(result){
                    if(process.env.PATINA_BROWSER_ARTIFACTS){
                        await mkdir(process.env.PATINA_BROWSER_ARTIFACTS,{recursive:true});
                        await writeFile(resolve(process.env.PATINA_BROWSER_ARTIFACTS,name+'-'+backend+'-'+label+'.png'),png);
                    }
                    return result;
                }
                await page.waitForTimeout(60);
            }
            throw Error('Missing presented '+label+' on '+backend+': '+errors.join('\n'));
        };
        const adapter = async () => canvas.evaluate((node,kind)=>{
            if(kind==='webgpu'){
                const configuration=node.getContext('webgpu')?.getConfiguration();
                if(!configuration)throw Error('WebGPU device missing');
                return configuration.device.adapterInfo.description || configuration.device.adapterInfo.architecture;
            }
            const gl=node.getContext('webgl2'),ext=gl?.getExtension('WEBGL_debug_renderer_info');
            if(!gl||navigator.gpu)throw Error('WebGL2 fallback missing');
            return ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):gl.getParameter(gl.RENDERER);
        },backend);
        return {browser,page,canvas,errors,logs,read,adapter};
    } catch(error) {await browser.close();throw error;}
}

export function count(pixels, expected) {
    let matches=0;
    for(let i=0;i<pixels.length;i+=4) {
        if(expected.every((v,k)=>Math.abs(v-pixels[i+k])<=2))matches++;
    }
    return matches;
}
