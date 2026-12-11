// The bundled Meadowbrook template, exported for the Web, plays: the player walks to Rowan
// the guide, the talk hint appears, E runs the guide's .pscript, and its greeting shows.
// Usage: node tools/export_verify/meadowbrook.mjs <exported web dir> <webgpu|webgl2>
// The player spawns at (64, 96); Rowan stands at (-160, 32). Walking left about 200 px and up
// about 40 px brings the player within talking reach (1.85 tiles).
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame} from '../browser_verify/game.mjs';

const [bundle,backend]=process.argv.slice(2);
const document=JSON.parse(await readFile(bundle+'/assets/scene.json','utf8'));
assert.ok(document.scripts['behaviors/guide.pscript'],'the guide script ships');
const files={'/assets/scene.json':'application/json'};
for(const path of Object.keys(document.manifest.files))
    files['/assets/'+path]=path.endsWith('.png')?'image/png':'application/octet-stream';
const {page,browser,adapter,read,errors,logs}=await openGame('authored_scene',[320,180],bundle,backend,undefined,files);
// The banner is a dark 304 x 34 box 8 px in from the bottom-left of the 320 x 180 view, with
// white text from (14, 146). A line too long for one row wraps to a second row from y = 156.
const dark=p=>{let n=0;for(let i=0;i<p.length;i+=4)if(p[i]<60&&p[i+1]<60&&p[i+2]<70)n++;return n/(p.length/4);};
const white=p=>{let n=0;for(let i=0;i<p.length;i+=4)if(p[i]>230&&p[i+1]>230&&p[i+2]>230)n++;return n;};
try {
    // Meadowbrook's map is drawn: the view is mostly not dark.
    await read([0,0,320,130],p=>dark(p)<0.2,'meadowbrook-map');
    const hold=async(key,ms)=>{await page.keyboard.down(key);await page.waitForTimeout(ms);await page.keyboard.up(key);};
    await hold('ArrowLeft',1400);
    await hold('ArrowUp',300);
    // In reach: the one-line hint "E: talk to Rowan" shows.
    const hint=await read([10,142,300,30],p=>{
        const box=dark(p);
        return box>0.5?box:false;
    },'meadowbrook-talk-hint');
    // The hint fits on one row.
    await read([14,157,280,8],p=>white(p)===0?'empty':false,'meadowbrook-hint-one-row');
    await page.keyboard.press('KeyE');
    // The guide's greeting is long enough to wrap onto the second row.
    const greeting=await read([14,157,280,8],p=>{const n=white(p);return n>=20?n:false;},'meadowbrook-greeting');
    assert.deepEqual(errors,[]);
    const said=logs.filter(l=>l.includes('PATINA_DIALOGUE'));
    assert.ok(said.some(l=>l.includes('Rowan: Welcome to Meadowbrook! The old bridge is east of here.')),said.join('\n'));
    console.log(JSON.stringify({backend,adapter:await adapter(),hint,greeting,said:said.map(l=>l.slice(l.indexOf('PATINA_DIALOGUE')))}));
} catch(error){console.error(logs.slice(-20));throw error;}finally{await browser.close();}
