// cargo build -p engine_assets --test browser_png_loader --target wasm32-unknown-unknown
// wasm-bindgen --target web --out-name png_loader --out-dir target/png-browser target/wasm32-unknown-unknown/debug/deps/browser_png_loader-<hash>.wasm
// PATINA_PLAYWRIGHT_ROOT=<playwright install> node tools/assets_verify/png.mjs target/png-browser
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const {chromium} = require('playwright');
const dir = process.argv[2];
const files = {
    rgb: 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAD0lEQVR4nGNgPG7yxZgDAAgKAixWAh1CAAAAAElFTkSuQmCC', gray: 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAAAAADRSSBWAAAAC0lEQVR4nGMQ3w8AAPAA1+uknAcAAAAASUVORK5CYII=', alpha: 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGPIv6fIUCn/nh0ADn8C/SSl54MAAAAASUVORK5CYII=', tagged: 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAAXNSR0IArs4c6QAAAA9JREFUeJxjYDxu8sWYAwAICgIsVgIdQgAAAABJRU5ErkJggg=='
};
const serve = createServer(async (req,res)=>{
    try {
        if (req.url === '/') { res.setHeader('Content-Type','text/html'); return res.end('<!doctype html>'); }
        const fixture = files[req.url.slice('/art/'.length)];
        if (req.url.startsWith('/art/') && fixture) {
            res.setHeader('Content-Type','image/png');
            return res.end(Buffer.from(fixture,'base64'));
        }
        if (!['/png_loader.js','/png_loader_bg.wasm'].includes(req.url)) { res.writeHead(404); return res.end(); }
        res.setHeader('Content-Type', req.url.endsWith('.js') ? 'text/javascript' : 'application/wasm');
        res.end(await readFile(resolve(dir,req.url.slice(1))));
    } catch (err) { res.writeHead(500); res.end(String(err)); }
});
await new Promise(resolve=>serve.listen(0,'127.0.0.1',resolve));
let browser;
try {
    browser=await chromium.launch({args:['--no-sandbox']});
    const page = await browser.newPage();
    await page.goto('http://127.0.0.1:'+serve.address().port);
    const result = await page.evaluate(async ()=>{
        const {default:init,ImageRequest}=await import('/png_loader.js');
        await init();
        const create = window.createImageBitmap.bind(window);
        const read = CanvasRenderingContext2D.prototype.getImageData;
        const close = ImageBitmap.prototype.close;
        let created=0, reads=0, closed=0, block=false;
        window.createImageBitmap=async (...args)=>{
            created++;
            if (block) throw new Error('test decoder unavailable');
            return create(...args);
        };
        CanvasRenderingContext2D.prototype.getImageData=function(...args){ reads++; return read.apply(this,args); };
        ImageBitmap.prototype.close=function(){ closed++; close.call(this); };
        const results=[];
        for (const name of ['rgb','gray','alpha','tagged','rgb']) {
            block=results.length===4;
            const request=new ImageRequest(name);
            try {
                const deadline = performance.now()+5000;
                let bytes;
                while (!(bytes=request.poll())) {
                    if (performance.now()>deadline) throw new Error('image timeout '+name);
                    await new Promise(r=>setTimeout(r,5));
                }
                results.push({pixels:Array.from(bytes), created, reads, closed});
            } finally { request.free(); }
        }
        return results;
    });
    const rgb = [1,199,52,255,244,51,8,255];
    assert.deepEqual(result, [
        {pixels:rgb, created:1, reads:1, closed:1},
        {pixels:[23,23,23,255,191,191,191,255], created:2, reads:2, closed:2},
        {pixels:[111,222,33,0,121,31,239,7], created:2, reads:2, closed:2},
        {pixels:rgb, created:2, reads:2, closed:2},
        {pixels:rgb, created:3, reads:2, closed:2},
    ]);
    console.log('Chromium '+browser.version()+' RGB and gray bitmaps match exact bytes; straight alpha, tagged PNG and missing bitmap API fallbacks pass.');
} finally { await browser?.close(); serve.close(); }
