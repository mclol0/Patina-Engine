import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openGame,count} from '../browser_verify/game.mjs';

const [,backend]=process.argv.slice(2);
const bundle=(await readFile(process.env.PATINA_AUTHORED_EXPORT || 'target/authored-export-path.txt','utf8')).trim();
const document=JSON.parse(await readFile(bundle+'/assets/scene.json','utf8'));
const files={'/assets/scene.json':'application/json'};
for(const path of Object.keys(document.manifest.files))files['/assets/'+path]=path.endsWith('.json')?'application/json':'application/octet-stream';
const {page,browser,adapter,read,errors,logs}=await openGame('authored_scene',[320,180],bundle,backend,undefined,files);
async function reference(name){
    const source=await readFile(new URL('../../testdata/aseprite/'+name+'.png',import.meta.url));
    return page.evaluate(async data=>{
        const image=await createImageBitmap(await (await fetch('data:image/png;base64,'+data)).blob());
        const ctx=new OffscreenCanvas(image.width,image.height).getContext('2d');ctx.drawImage(image,0,0);
        return Array.from(ctx.getImageData(0,0,image.width,image.height).data);
    },source.toString('base64'));
}
try {
    const sprite=await reference('basic-16x16'),tiles=await reference('tilemap');
    function matches(actual,start,stride,source,size){
        let n=0;
        for(let y=0;y<size;y++)for(let x=0;x<size;x++){
            const s=(y*size+x)*4;if(source[s+3]!==255)continue;
            const p=(start+y*stride+x)*4;
            if(![0,1,2].every(i=>Math.abs(actual[p+i]-source[s+i])<=2))return 0;
            n++;
        }return n;
    }
    const actorPixels=await read([160,90,16,16],p=>matches(p,0,16,sprite,16),'placed-png');
    const tilePixels=await read([120,90,32,32],p=>matches(p,0,32,tiles,32),'native-tilemap');
    const particlePixels=await read([196,86,8,8],p=>count(p,[255,0,255])>=48,'authored-particles');
    await page.keyboard.down('ArrowRight');await page.waitForTimeout(400);await page.keyboard.up('ArrowRight');
    const moved=await read([160,90,140,16],p=>{
        if(matches(p,0,140,sprite,16))return false;
        for(let x=2;x<125;x++)if(matches(p,x,140,sprite,16))return x;
        return false;
    },'keyboard-move');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),actorPixels,tilePixels,particlePixels,moved}));
} catch(error){console.error(logs);throw error;}finally{await browser.close();}
