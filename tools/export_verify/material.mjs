// A Web export carries an entity's 2D material: the signpost bound to the ink material is dyed
// by its shader, and the plain one beside it is drawn as painted.
// Usage: node tools/export_verify/material.mjs <exported web dir> <webgpu|webgl2>
// The scene (build_scenes.py material) puts the camera at (96, 128): the plain signpost at
// world (0, 96) is on screen at (64, 58) and the dyed one at (160, 96) at (224, 58).
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame} from '../browser_verify/game.mjs';

const [bundle,backend]=process.argv.slice(2);
const document=JSON.parse(await readFile(bundle+'/assets/scene.json','utf8'));
const files={'/assets/scene.json':'application/json'};
for(const path of Object.keys(document.manifest.files))
    files['/assets/'+path]=path.endsWith('.png')?'image/png':path.endsWith('.wgsl')?'text/plain':'application/octet-stream';
assert.ok(files['/assets/materials/ink.material.json']&&files['/assets/materials/ink.wgsl'],'material files ship');
const {page,browser,adapter,read,errors,logs}=await openGame('authored_scene',[320,180],bundle,backend,undefined,files);
try {
    const atlas=await readFile(bundle+'/assets/patina/starter_atlas.png');
    // The signpost is atlas rectangle (160, 64, 32, 32).
    const sign=await page.evaluate(async data=>{
        const image=await createImageBitmap(await (await fetch('data:image/png;base64,'+data)).blob());
        const ctx=new OffscreenCanvas(image.width,image.height).getContext('2d');ctx.drawImage(image,0,0);
        return Array.from(ctx.getImageData(160,64,32,32).data);
    },atlas.toString('base64'));
    // Opaque signpost texels drawn unchanged at (x, y), allowing 1 px of placement slack.
    const matching=(x,y)=>p=>{
        let best=0;
        for(let dy=0;dy<=2;dy++)for(let dx=0;dx<=2;dx++){
            let n=0;
            for(let sy=0;sy<32;sy++)for(let sx=0;sx<32;sx++){
                const s=(sy*32+sx)*4;if(sign[s+3]!==255)continue;
                const q=((sy+dy)*34+sx+dx)*4;
                if([0,1,2].every(i=>Math.abs(p[q+i]-sign[s+i])<=2))n++;
            }
            best=Math.max(best,n);
        }
        return best;
    };
    const opaque=sign.filter((v,i)=>i%4===3&&v===255).length;
    const plain=await read([63,57,34,34],p=>{const n=matching()(p);return n===opaque?n:false;},'material-plain');
    // The dyed signpost keeps almost none of its painted texels.
    // and is drawn dyed: the ink shader multiplies by teal (0.1, 0.6, 0.7), so the wood turns
    // dark with blue above red, unlike the bright meadow around it.
    const teal=p=>{let n=0;for(let i=0;i<p.length;i+=4)if(p[i]<45&&p[i+2]>p[i]+10)n++;return n;};
    const dyed=await read([223,57,34,34],p=>{const n=matching()(p);const t=teal(p);return n<opaque/4&&t>=opaque/2?t:false;},'material-dyed');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),opaque,plain,dyedTexels:dyed}));
} catch(error){console.error(logs.slice(-20));throw error;}finally{await browser.close();}
