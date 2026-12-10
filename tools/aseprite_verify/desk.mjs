import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const files={'/assets/layers_and_tags.aseprite':'application/octet-stream','/assets/indexed.aseprite':'application/octet-stream','/assets/tilemap.aseprite':'application/octet-stream','/assets/tilemap_external.aseprite':'application/octet-stream'};
const {page,browser,read,adapter,errors}=await openGame('aseprite_desk',[380,220],bundle,backend,undefined,files);
const receipts=[];
async function expected(stem) {
    const b=await readFile(new URL('../../testdata/aseprite/'+stem+'.png',import.meta.url));
    return page.evaluate(async data=>{
        const bitmap=await createImageBitmap(await (await fetch('data:image/png;base64,'+data)).blob());
        const ctx=new OffscreenCanvas(bitmap.width,bitmap.height).getContext('2d');
        ctx.drawImage(bitmap,0,0);return Array.from(ctx.getImageData(0,0,bitmap.width,bitmap.height).data);
    },b.toString('base64'));
}
async function exported(stem,side,scale,rose=false) {
    const rgba=await expected(stem),n=side*scale;
    const seen=await read([(380-n)/2,100-n/2,n,n],pixels=>{
        let tested=0,matched=0;
        for(let y=0;y<side;y++)for(let x=0;x<side;x++){
            const a=(y*side+x)*4, b=((y*scale+Math.floor(scale/2))*n+x*scale+Math.floor(scale/2))*4;
            const alpha=rgba[a+3]/255;
            const [xx,yy]=[(380-n)/2+x*scale+Math.floor(scale/2),100-n/2+y*scale+Math.floor(scale/2)];
            const checker=(Math.floor(xx/8)+Math.floor(yy/8))%2===0?[70,80,72]:[80,90,81];
            if(alpha===0){if(!checker.every((c,i)=>Math.abs(c-pixels[b+i])<=2))return false;continue;}
            if(alpha!==1){if(!rose && !checker.every((c,i)=>Math.abs(rgba[a+i]*alpha+c*(1-alpha)-pixels[b+i])<=2))return false;continue;}
            tested++;
            if(rose ? Math.abs(pixels[b]-230)<2 && pixels[b+1]>=75 && pixels[b+1]<=149 && pixels[b+2]>=130 && pixels[b+2]<=209
                : [0,1,2].every(i=>Math.abs(rgba[a+i]-pixels[b+i])<3))matched++;
        }
        return matched===tested&&matched>0&&matched;
    },stem+(rose?'-rose':''));
    receipts.push({stem,rose,pixels:seen});
}
async function press(key){await page.keyboard.down(key);await page.waitForTimeout(85);await page.keyboard.up(key);}
try {
    await exported('layers_and_tags_01',16,5);
    await press('t');await exported('layers_and_tags_02',16,5);
    await press('Space');await exported('layers_and_tags_03',16,5);
    await press('Space');await press('2');await exported('indexed_01',64,1);
    await press('p');await exported('indexed_01',64,1,true);
    await press('p');await exported('indexed_01',64,1);
    await press('3');await exported('tilemap',32,1);
    const loaded=await page.evaluate(()=>performance.getEntriesByType('resource').map(e=>new URL(e.name).pathname));
    for(const file of Object.keys(files))assert.ok(loaded.includes(file),'native source requested over HTTP '+file);
    assert.deepEqual(errors,[]);console.log(JSON.stringify({backend,adapter:await adapter(),receipts}));
} finally {await browser.close();}
