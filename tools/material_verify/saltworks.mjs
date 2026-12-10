// Compare the actual rendered harbour under each game-authored WGSL hook.
import assert from 'node:assert/strict';
import {openGame} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,errors,logs,read,adapter}=await openGame('saltworks',[400,195],bundle,backend);
try {
    async function waitMode(mode) {
        await page.waitForTimeout(60);
        const deadline=Date.now()+30_000;
        while(!logs.some(v=>v.includes('saltworks mode='+mode+' ready=true builds=3'))) {
            if(errors.length || Date.now()>=deadline) throw Error('Material warmup failed: '+[...errors,...logs].join('\n'));
            await page.waitForTimeout(80);
        }
    }
    await waitMode('Water');
    const device=await adapter();
    await canvas.click({position:{x:10,y:10}});
    await page.keyboard.press('Space',{delay:100});
    await page.keyboard.press('0',{delay:100});
    await waitMode('Original');
    const region=[100,36,210,135];
    const grab=(label)=>read(region,p=>p,label);
    const original=await grab('original');
    const changed=(a,b,lo,hi)=>{
        let n=0;
        for(let y=lo;y<hi;y++)for(let x=0;x<region[2];x++){
            const i=((y-region[1])*region[2]+x)*4;
            if(Math.abs(a[i]-b[i])+Math.abs(a[i+1]-b[i+1])+Math.abs(a[i+2]-b[i+2])>5)n++;
        }
        return n;
    };
    await page.keyboard.press('1',{delay:100});
    const water=await read(region,p=>changed(original,p,125,170)>20&&p,'water');
    assert.equal(changed(original,water,36,85),0,'water leaves the upper wharf intact');
    await page.keyboard.press('2',{delay:100});
    await waitMode('Heat');
    const heat=await read(region,p=>changed(original,p,65,100)>25&&p,'heat');
    assert.equal(changed(original,heat,150,170),0,'heat stays inside its authored band');
    await page.keyboard.press('3',{delay:100});
    await waitMode('Damage');
    const tinted=await read(region,p=>changed(original,p,37,47)>150&&p,'damage');
    const tint=[255,64,13];
    for(let c=0;c<3;c++){
        const expected=Math.round(original[c]*0.75+tint[c]*0.25);
        assert.ok(Math.abs(tinted[c]-expected)<=2,'damage tint pixel channel '+c+' '+tinted[c]+' vs '+expected);
    }
    assert.ok(!logs.some(v=>/saltworks mode=.+ builds=(?:[4-9]|[1-9]\d+)/.test(v)),'a draw triggered a rebuild');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:device,builds:3,waterPixels:changed(original,water,125,170),heatPixels:changed(original,heat,65,100),tint:tinted.slice(0,3)}));
} finally {await browser.close();}
