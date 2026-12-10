// Prove that mouse clicks select the corresponding real NPC in the presented inspection panel.
import assert from 'node:assert/strict';
import {openGame,count} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,errors,read,adapter}=await openGame('town_day',[530,292],bundle,backend);
try {
    const teal=[113,204,184], amber=[241,175,98];
    const title=(name,ink)=>read([330,20,110,22],pixels=>count(pixels,ink)>30,name);
    await title('resident',amber);
    const device=await adapter();
    await canvas.click({position:{x:20,y:20}});
    await page.keyboard.press('Space',{delay:100});
    await page.keyboard.press('r',{delay:100});
    // Tick one while paused. The guard is in the lane and the resident is beside the house.
    await canvas.click({position:{x:160,y:316},delay:120});
    await title('guard',teal);
    await canvas.click({position:{x:96,y:220},delay:120});
    await title('resident-again',amber);
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:device,actors:['resident','guard','resident']}));
} finally {await browser.close();}
