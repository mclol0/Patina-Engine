// A Web export of a starter scene plays like Studio's Play mode: the player is drawn from the
// starter art, walks with the arrow keys, stops at the Collision layer, and the camera follows.
// Usage: node tools/export_verify/starter.mjs <exported web dir> <webgpu|webgl2>
// The scene (build_scenes.py starter) spawns the player at (64, 96) on a 32 px grid
// painted from (-2, -2) to (23, 13), with a Collision wall down column 8.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame} from '../browser_verify/game.mjs';

const [bundle,backend]=process.argv.slice(2);
const document=JSON.parse(await readFile(bundle+'/assets/scene.json','utf8'));
const files={'/assets/scene.json':'application/json'};
for(const path of Object.keys(document.manifest.files))
    files['/assets/'+path]=path.endsWith('.png')?'image/png':'application/octet-stream';
const {page,browser,adapter,read,errors,logs}=await openGame('authored_scene',[320,180],bundle,backend,undefined,files);
try {
    const atlas=await readFile(bundle+'/assets/patina/starter_atlas.png');
    // The explorer is atlas rectangle (0, 96, 31, 66).
    const hero=await page.evaluate(async data=>{
        const image=await createImageBitmap(await (await fetch('data:image/png;base64,'+data)).blob());
        const ctx=new OffscreenCanvas(image.width,image.height).getContext('2d');ctx.drawImage(image,0,0);
        return Array.from(ctx.getImageData(0,96,31,66).data);
    },atlas.toString('base64'));
    // Find the explorer's opaque pixels with its top-left within 2 px of (x, y) on screen.
    const find=(x,y)=>p=>{
        const W=39,H=74;
        for(let dy=0;dy<=4;dy++)for(let dx=0;dx<=4;dx++){
            let ok=true;
            for(let sy=0;sy<66&&ok;sy++)for(let sx=0;sx<31;sx++){
                const s=(sy*31+sx)*4;if(hero[s+3]!==255)continue;
                const q=((sy+dy)*W+sx+dx)*4;
                if(![0,1,2].every(i=>Math.abs(p[q+i]-hero[s+i])<=2)){ok=false;break;}
            }
            if(ok)return [x-2+dx,y-2+dy];
        }
        return false;
    };
    // The camera starts on the player's feet (80, 128), kept inside the map: (96, 128). The
    // explorer's top-left is at world (65, 62), so on screen at (65 - 96 + 160, 62 - 128 + 90).
    const start=await read([127,22,39,74],find(129,24),'starter-player');
    // Walking right, the player stops with its box against the wall at x = 256 (x = 232) and
    // the camera follows its feet to x = 248: the explorer is drawn at (233 - 248 + 160, 24).
    await page.keyboard.down('ArrowRight');await page.waitForTimeout(2500);await page.keyboard.up('ArrowRight');
    const stopped=await read([143,22,39,74],find(145,24),'starter-wall-stop');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),start,stopped}));
} catch(error){console.error(logs);throw error;}finally{await browser.close();}
