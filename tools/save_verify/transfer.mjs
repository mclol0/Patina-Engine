// Build the slot_transfer Wasm test host and run wasm-bindgen with --target web --out-name town.
// PATINA_PLAYWRIGHT_ROOT=<install> node tools/save_verify/transfer.mjs target/save-browser
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFile, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve, sep} from 'node:path';
import {spawnSync} from 'node:child_process';

const out = resolve(process.argv[2]);
const {chromium} = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'))('playwright');
const html = `<!doctype html><meta charset="utf-8"><title>Meadowbrook save transfer</title>
<canvas width="160" height="96" aria-label="Meadowbrook tile map"></canvas>
<button id="save">Save</button><button id="load">Load</button>
<script type="module">
import init, {Meadowbrook, load_town, export_slot, compare_and_swap} from '/town.js';
await init(); let town = new Meadowbrook();
const canvas = document.querySelector('canvas'); const ctx = canvas.getContext('2d');
function draw() {
    const map = JSON.parse(town.map());
    map.tiles.forEach((tile,i) => {ctx.fillStyle = ({0:'#416649',1:'#617d4b',2:'#557346',3:'#b59c70'})[tile] || '#719450'; ctx.fillRect((i%20)*8,Math.floor(i/20)*8,8,8);});
    map.figures.forEach(e => {ctx.fillStyle = e.kind==='npc.ranger'?'#ebc780':e.kind==='prop.cottage'?'#8c4b47':'#315342'; ctx.fillRect(80+e.x/4-2,48+e.y/4-3,4,6);});
    window.mapState = map; window.stateDigest = town.digest();
}
window.onkeydown = e => {const move=({ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]})[e.key]; if(move){town.step(...move);draw();}};
document.querySelector('#save').onclick = async () => {const image=ctx.getImageData(0,0,160,96);await town.save(160,96,new Uint8Array(image.data.buffer));window.saved=true;};
document.querySelector('#load').onclick = async () => {town.free();town=await load_town();draw();window.loaded=true;};
window.exportSlot=export_slot;window.checkRace=compare_and_swap;draw();
</script>`;
const server=createServer(async(req,res)=>{
    try {
        if(req.url==='/'){res.setHeader('Content-Type','text/html');res.end(html);return;}
        const path=resolve(out, '.'+new URL(req.url,'http://localhost').pathname);
        if(!path.startsWith(out+sep))throw Error('outside fixture directory');
        res.setHeader('Content-Type',path.endsWith('.wasm')?'application/wasm':'text/javascript');
        res.end(await readFile(path));
    }catch{res.writeHead(404);res.end();}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
let browser;
try {
    browser=await chromium.launch({args:['--no-sandbox']});
    const page=await browser.newPage();page.on('pageerror',e=>console.error(e));
    await page.goto(`http://127.0.0.1:${server.address().port}`);await page.waitForFunction(()=>window.mapState);
    const start=await page.evaluate(()=>({map:window.mapState,digest:window.stateDigest}));
    await page.keyboard.press('ArrowRight');await page.keyboard.press('ArrowDown');
    const moved=await page.evaluate(()=>({map:window.mapState,digest:window.stateDigest}));
    assert.notEqual(start.digest,moved.digest);const ranger=m=>m.map.figures.find(f=>f.kind==='npc.ranger');
    assert.equal(ranger(moved).x,ranger(start).x+16);assert.equal(ranger(moved).y,ranger(start).y+16);
    await page.click('#save');await page.waitForFunction(()=>window.saved);
    await page.reload();await page.waitForFunction(()=>window.mapState);
    assert.equal(await page.evaluate(()=>window.stateDigest),start.digest);
    await page.click('#load');await page.waitForFunction(()=>window.loaded);
    assert.deepEqual(await page.evaluate(()=>({map:window.mapState,digest:window.stateDigest})),moved);
    assert.equal(await page.evaluate(()=>window.checkRace()),true);
    const bytes=await page.evaluate(async()=>Array.from(await window.exportSlot()));
    const exported=resolve(out,'meadowbrook.sav');await writeFile(exported,Uint8Array.from(bytes));
    const desktop=spawnSync('cargo',['test','--locked','-p','engine_editor','--test','slot_transfer','--','--exact','import_played_browser_slot_into_desktop'],{stdio:'inherit',env:{...process.env,PATINA_BROWSER_SAVE_EXPORT:exported,PATINA_BROWSER_SAVE_DIGEST:moved.digest}});
    assert.equal(desktop.status,0,'actual browser archive imports into the desktop slot');
    console.log(JSON.stringify({browser:browser.version(),slot:'adventure',ranger:ranger(moved),bytes:bytes.length,digest:moved.digest}));
}finally{if(browser)await browser.close();await new Promise(resolve=>server.close(resolve));}
