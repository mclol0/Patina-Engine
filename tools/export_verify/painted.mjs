// A Web export of a scene painted with the starter palette draws Studio's starter art.
// Usage: node tools/export_verify/painted.mjs <exported web dir> <webgpu|webgl2>
// The scene (build_scenes.py painted) paints Ground tile 1 (meadow grass) at cell (0, 0) and tall grass on Decor at
// cells (2..4, 1), and has no actors, so the camera sits at the origin: cell (0, 0) fills
// screen (160..192, 90..122) of the 320 x 180 frame.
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
    // Meadow grass is the tall-grass Wang variant 6, at (192, 32) in the atlas.
    const grass=await page.evaluate(async data=>{
        const image=await createImageBitmap(await (await fetch('data:image/png;base64,'+data)).blob());
        const ctx=new OffscreenCanvas(image.width,image.height).getContext('2d');ctx.drawImage(image,0,0);
        return Array.from(ctx.getImageData(192,32,32,32).data);
    },atlas.toString('base64'));
    const same=(a,b)=>[0,1,2].every(i=>Math.abs(a[i]-b[i])<=2);
    const grassPixels=await read([160,90,32,32],p=>{
        for(let i=0;i<p.length;i+=4)if(!same(p.slice(i,i+3),grass.slice(i,i+3)))return 0;
        return p.length/4;
    },'painted-ground');
    // Tall grass is blended over the meadow half a tile in: around world (80..112, 16..48).
    const tallGrassPixels=await read([240,106,32,32],p=>{
        let differs=0;
        for(let i=0;i<p.length;i+=4)if(!same(p.slice(i,i+3),grass.slice(i,i+3)))differs++;
        return differs>=64?differs:0;
    },'painted-tall-grass');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),grassPixels,tallGrassPixels}));
} catch(error){console.error(logs);throw error;}finally{await browser.close();}
