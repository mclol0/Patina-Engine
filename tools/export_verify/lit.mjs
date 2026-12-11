// A Web export with an authored point light glows around the light and leaves the rest of the
// map as painted. Usage: node tools/export_verify/lit.mjs <exported web dir> <webgpu|webgl2>
// The scene (build_scenes.py lit) is an even meadow; the camera starts at (96, 128), so the
// lamp at world (64, 160) is on screen at (128, 122).
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame} from '../browser_verify/game.mjs';

const [bundle,backend]=process.argv.slice(2);
const document=JSON.parse(await readFile(bundle+'/assets/scene.json','utf8'));
const files={'/assets/scene.json':'application/json'};
for(const path of Object.keys(document.manifest.files))
    files['/assets/'+path]=path.endsWith('.png')?'image/png':'application/octet-stream';
const {page,browser,adapter,read,errors,logs}=await openGame('authored_scene',[320,180],bundle,backend,undefined,files);
const luma=p=>{let s=0;for(let i=0;i<p.length;i+=4)s+=0.299*p[i]+0.587*p[i+1]+0.114*p[i+2];return s/(p.length/4);};
try {
    // Away from the lamp the meadow is unlit; next to it, the same meadow is brighter.
    const far=await read([272,8,32,32],p=>{const l=luma(p);return l>40?l:false;},'lit-far');
    const near=await read([112,106,32,32],p=>{const l=luma(p);return l>far*1.1?l:false;},'lit-near');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),far:Math.round(far),near:Math.round(near)}));
} catch(error){console.error(logs.slice(-20));throw error;}finally{await browser.close();}
