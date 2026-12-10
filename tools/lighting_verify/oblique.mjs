// cargo xtask web-build --example oblique_world2d
// PATINA_PLAYWRIGHT_ROOT=<playwright install> node tools/lighting_verify/oblique.mjs target/web-dist/oblique_world2d
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';
const {chromium}=createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'))('playwright');
const dir=process.argv[2];
if (!dir) throw new Error('Expected the oblique_world2d web bundle directory.');
const args=['--disable-features=WebGPU','--disable-webgpu','--enable-webgl'];
if (process.env.PATINA_SOFTWARE_GL === '1') args.push('--use-angle=swiftshader','--enable-unsafe-swiftshader');
const browser=await chromium.launch({args});
try {
    const page=await browser.newPage({viewport:{width:256,height:256}});
    const errors=[], messages=[];
    page.on('pageerror',error=>errors.push(error.message));
    page.on('console',message=>{
        const line=message.text();
        if (line.includes('[oblique_world2d]')) messages.push(line);
        if (message.type()==='error' || /GL_INVALID|shader compilation failed/i.test(line)) errors.push(line);
    });
    const files={'/':'text/html','/oblique_world2d.js':'text/javascript','/oblique_world2d_bg.wasm':'application/wasm','/manifest.webmanifest':'application/manifest+json','/icon-192.png':'image/png','/icon-512.png':'image/png'};
    await page.route('http://127.0.0.1:7315/**',async route=>{
        const path=new URL(route.request().url()).pathname;
        if (!(path in files)) {await route.fulfill({status:404});return;}
        await route.fulfill({contentType:files[path],body:await readFile(resolve(dir,path==='/'?'index.html':path.slice(1)))});
    });
    await page.goto('http://127.0.0.1:7315');
    const canvas=page.locator('canvas');
    await canvas.click();
    const points=[[9,13],[20,13],[23,13],[18,12],[19,22],[4,4]];
    async function sample(key,wanted){
        const deadline=Date.now()+30000;
        while (!messages.some(line=>line.includes(wanted))) {
            if(errors.length || Date.now()>deadline) throw new Error('Waiting for '+wanted+'; '+[...errors,...messages].join('\n'));
            await page.keyboard.press(key);
            await page.waitForTimeout(100);
        }
        await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        const shot=(await canvas.screenshot()).toString('base64');
        return page.evaluate(async ({shot,points})=>{
            const image=await createImageBitmap(await (await fetch('data:image/png;base64,'+shot)).blob());
            const surface=new OffscreenCanvas(image.width,image.height);
            const ctx=surface.getContext('2d');
            ctx.drawImage(image,0,0);
            image.close();
            return points.map(([x,y])=>Array.from(ctx.getImageData((x+0.5)*surface.width/32,(y+0.5)*surface.height/32,1,1).data));
        },{shot,points});
    }
    const raw=await sample('1','backend=Some(Gl) tier=Off maps=0 graded=false');
    const expected=[[248,100,0,255],[240,200,0,255],[128,0,120,255],[100,70,75,255],[0,50,0,255],[0,50,0,255]];
    for (let i=0;i<expected.length;i++){
        assert.ok(raw[i].every((v,k)=>Math.abs(v-expected[i][k])<=1), 'raw '+points[i]+' '+raw[i]+' vs '+expected[i]);
    }
    const lit=await sample('2','backend=Some(Gl) tier=Lit maps=1 graded=false');
    assert.deepEqual(lit[1],raw[1], 'exposed surface');
    assert.deepEqual(lit[3],raw[3], 'alpha and additive particles over the ramp');
    assert.deepEqual(lit[4],[0,0,0,255], 'ramp occludes the ground beneath it');
    const graded=await sample('3','backend=Some(Gl) tier=Lit maps=1 graded=true');
    assert.ok(graded[1][0]>0 && graded[1][1]>0, 'lamp illuminates the ramp under a black environmental grade');
    assert.deepEqual(graded[3],[0,0,0,255], 'opaque particles replace the underlying lamp share');
    assert.deepEqual(graded[5],[0,0,0,255], 'unlit ground takes the black grade');
    assert.deepEqual(errors,[]);
    const gpu=await canvas.evaluate(node=>{
        const gl=node.getContext('webgl2');
        const ext=gl.getExtension('WEBGL_debug_renderer_info');
        return ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):gl.getParameter(gl.RENDERER);
    });
    console.log(JSON.stringify({chromium:browser.version(),gpu,points,raw,lit,graded}));
} finally { await browser.close(); }
