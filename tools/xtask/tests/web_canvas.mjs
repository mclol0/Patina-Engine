// cargo xtask web-build --example clear
// PATINA_PLAYWRIGHT_ROOT=<installation> node tools/xtask/tests/web_canvas.mjs target/web-dist/clear
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const root = resolve(process.argv[2]);
const {chromium} = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'))('playwright');
const files = new Map(Object.entries({'/':'text/html', '/clear.js':'text/javascript','/clear_bg.wasm':'application/wasm','/manifest.webmanifest':'application/manifest+json','/icon-192.png':'image/png','/icon-512.png':'image/png'}));
const server = createServer(async (req,res) => {
    if (!files.has(req.url)) {res.writeHead(404).end();return;}
    try {res.writeHead(200, {'Content-Type':files.get(req.url)}).end(await readFile(resolve(root,req.url==='/'?'index.html':req.url.slice(1))));}
    catch { res.end(); }
});
await new Promise(r => server.listen(0,'127.0.0.1',r));
let browser;
try {
    browser=await chromium.launch({args:['--disable-webgpu','--use-angle=swiftshader','--enable-unsafe-swiftshader']});
    for (const fallback of [false,true]) {
        const page=await browser.newPage({viewport:{width:800,height:500},deviceScaleFactor:2});
        if (fallback) await page.addInitScript(() => { delete ResizeObserverEntry.prototype.devicePixelContentBoxSize; });
        await page.goto('http://127.0.0.1:'+server.address().port);
        const c=page.locator('canvas');
        await page.waitForFunction(() => document.querySelector('canvas').width !== 300);
        const box = () => page.evaluate(async () => {
            const c=document.querySelector('canvas');
            return await new Promise(resolve => {
                const o=new ResizeObserver(([e])=>{
                    const b=e.devicePixelContentBoxSize?.[0]; o.disconnect();
                    resolve([b?.inlineSize ?? Math.round(e.contentRect.width*devicePixelRatio),b?.blockSize ?? Math.round(e.contentRect.height*devicePixelRatio)]);
                }); o.observe(c);
            });
        });
        for (const [w,h] of [[257,113],[324,224]]) {
            await c.evaluate((el,[w,h])=>{el.style.width=w+'px';el.style.height=h+'px';},[w,h]);
            const expected=await box();
            assert.deepEqual(await c.evaluate(el=>[el.clientWidth,el.clientHeight]),[w,h]);
            await page.waitForFunction(([w,h])=>{const c=document.querySelector('canvas');return c.width===w && c.height===h;},expected,{timeout:10000});
        }
        const manifest=await page.evaluate(async()=>await (await fetch(document.querySelector('link[rel=manifest]').href)).json());
        assert.equal(manifest.display,'standalone');
        for (const icon of manifest.icons) assert.equal((await page.request.get(new URL(icon.src,page.url()).href)).status(),200);
        console.log('Embedded canvas resized at DPR 2 with '+(fallback?'content-rect fallback':'device-pixel content box'));
        await page.close();
    }
} finally { await browser?.close();server.close(); }
