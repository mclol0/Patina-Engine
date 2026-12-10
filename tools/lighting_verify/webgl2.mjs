// Run after `cargo xtask web-build --example proxy_lighting --release`.
// node tools/lighting_verify/webgl2.mjs <bundle-dir> [p95-budget-ms]
// Set PATINA_PLAYWRIGHT_ROOT to a directory with an installed Playwright.
// The optional p95 threshold is for a specific device/driver. Results include
// renderer identity and viewport so software runs can be kept separate.
import {createHash} from 'node:crypto';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const dir = process.argv[2];
if (!dir) throw new Error('Expected the proxy_lighting web bundle directory.');
const limit = process.argv[3] === undefined ? undefined : Number(process.argv[3]);
if (limit !== undefined && !(Number.isFinite(limit) && limit > 0))
  throw new Error('Expected a positive p95 frame-time budget in milliseconds.');
const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const {chromium} = require('playwright');
const server = createServer(async (request, response) => {
  const file = new URL(request.url, 'http://localhost').pathname;
  const types = {'/':'text/html','/index.html':'text/html','/proxy_lighting.js':'text/javascript','/proxy_lighting_bg.wasm':'application/wasm','/manifest.webmanifest':'application/manifest+json','/icon-192.png':'image/png','/icon-512.png':'image/png'};
  if (!Object.hasOwn(types,file)) { response.writeHead(404).end(); return; }
  try {
    const bytes = await readFile(resolve(dir, file === '/' ? 'index.html' : file.slice(1)));
    response.writeHead(200, {'Content-Type':types[file]}).end(bytes);
  } catch { response.writeHead(404).end(); }
});
await new Promise(resolve => server.listen(0, '127.0.0.1',resolve));
let browser;
try {
  const args=['--disable-features=WebGPU','--disable-webgpu','--enable-webgl'];
  if (process.env.PATINA_SOFTWARE_GL === '1') args.push('--use-angle=swiftshader','--enable-unsafe-swiftshader');
  browser=await chromium.launch({args});
  for (const viewport of [{width:1920,height:1080},{width:800,height:450}]) {
    const page=await browser.newPage({viewport});
    const messages=[];
    const errors=[];
    page.on('pageerror', err=>errors.push(err.message));
    page.on('console', msg=>{
      const line=msg.text();
      if (line.includes('[proxy_lighting]')) messages.push(line);
      if (msg.type()==='error' || /GL_INVALID|shader compilation failed/i.test(line)) errors.push(line);
    });
    await page.goto('http://127.0.0.1:'+server.address().port);
    const canvas=page.locator('canvas');
    await canvas.click();
    const hashes = new Set();
    for (const [key,tier,maps] of [['1','Off',0],['2','ProxyMask',0],['3','Lit',1],['4','Lit',1]]) {
      await page.keyboard.press(key);
      const wanted='backend=Some(Gl) tier='+tier+' maps='+maps+' sprites=181 graded='+(key==='4');
      const deadline=Date.now()+30000;
      while (!messages.some(m=>m.includes(wanted))) {
        if (errors.length || Date.now()>deadline) throw new Error('Waiting for '+wanted+'; '+[...errors,...messages].join('\n'));
        await page.waitForTimeout(80);
        // Startup may still be compiling the initial pipeline.
        if (!messages.some(m=>m.includes(wanted))) await page.keyboard.press(key);
      }
      const times=await page.evaluate(async()=>{
        const step=()=>new Promise(resolve=>requestAnimationFrame(resolve));
        const t=[];
        let last=await step();
        for(let i=0;i<76;i++){
          const now=await step();
          if(i>=12)t.push(now-last);
          last=now;
        }
        return t.sort((a,b)=>a-b);
      });
      const screenshot=await canvas.screenshot();
      const hash=createHash('sha256').update(screenshot).digest('hex');
      const probe=await page.evaluate(async png=>{
        const img=new Image();
        img.src='data:image/png;base64,'+png;
        await img.decode();
        const buffer=document.createElement('canvas');
        buffer.width=1;buffer.height=1;
        const ctx=buffer.getContext('2d');
        ctx.drawImage(img,Math.floor(img.width/2),Math.floor(img.height/2),1,1,0,0,1,1);
        return Array.from(ctx.getImageData(0,0,1,1).data);
      },screenshot.toString('base64'));
      const wantedGreen=key==='4'?122:244;
      if (probe[0]>1 || Math.abs(probe[1]-wantedGreen)>1 || probe[2]>1 || probe[3]!==255)
        throw new Error(tier+' centre particle read '+probe+', expected green '+wantedGreen);
      if(hashes.has(hash)) throw new Error(tier+' produced the same canvas as an earlier tier');
      hashes.add(hash);
      const renderer=await page.evaluate(()=>{
        const gl=document.querySelector('canvas').getContext('webgl2');
        const ext=gl.getExtension('WEBGL_debug_renderer_info');
        return ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):gl.getParameter(gl.RENDERER);
      });
      const p95=times[Math.ceil(times.length*.95)-1];
      console.log(JSON.stringify({chromium:browser.version(),renderer,viewport,tier,graded:key==='4',probe,frames:times.length,median_ms:times[times.length/2],p95_ms:p95,sha256:hash}));
      if(errors.length) throw new Error(errors.join('\n'));
      if(limit!==undefined && p95>limit) throw new Error(tier+' exceeded p95 budget '+limit+' ms');
    }
    await page.close();
  }
} finally {
  await browser?.close();
  server.close();
}
