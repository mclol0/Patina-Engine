import assert from 'node:assert/strict';
import {openGame,count} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const files={'/assets/courier.png':'image/png','/assets/courier.sprite.json':'application/json'};
const {browser,page,canvas,read,adapter,errors}=await openGame('courier_states',[288,164],bundle,backend,undefined,files);
const jacket=[70,122,165,255], flag=[229,90,80,255];
try{
    await read([75,93,28,25],p=>count(p,jacket)>20,'idle');
    await canvas.click({position:{x:30,y:60}});
    await page.keyboard.down('ArrowRight');
    await read([112,92,80,25],p=>count(p,jacket)>20,'walking');
    await page.keyboard.up('ArrowRight');
    await page.keyboard.down('Space');await page.waitForTimeout(50);await page.keyboard.up('Space');
    const raised=await read([100,87,175,31],p=>count(p,flag)>=20&&count(p,flag),'signal');
    await read([100,87,175,31],p=>count(p,flag)===0&&count(p,jacket)>20,'returned');
    // The bitmap HUD's rightmost glyph is the real flag_up frame-event count.
    await read([0,137,288,7],pixels=>{
        const on=(x,y)=>Math.abs(pixels[(y*288+x)*4]-170)<=2;
        let right=-1;
        for(let x=0;x<288;x++)for(let y=0;y<7;y++)if(on(x,y))right=x;
        if(right<2)return false;
        return [2,6,2,2,2,2,7].every((mask,y)=>mask===(Number(on(right-2,y))*4+Number(on(right-1,y))*2+Number(on(right,y))));
    },'frame-event-count');
    const requested=await page.evaluate(()=>performance.getEntriesByType('resource').map(e=>new URL(e.name).pathname));
    assert.ok(Object.keys(files).every(f=>requested.includes(f)));
    assert.deepEqual(errors,[]);console.log(JSON.stringify({backend,adapter:await adapter(),flagPixels:raised}));
}finally{await browser.close();}
