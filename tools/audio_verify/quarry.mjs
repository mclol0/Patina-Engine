// Verify navigation around the actual acoustic wall, room transitions, and real device buffers.
import assert from 'node:assert/strict';
import {openGame,count} from '../browser_verify/game.mjs';
import {waitForAudio} from '../browser_verify/engines.mjs';
const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,read,logs,errors,adapter}=await openGame('echo_quarry',[360,184],bundle,backend,
    page=>page.addInitScript(()=>{
        window.quarrySound={buffers:0,energy:0,peak:0};
        const start=AudioBufferSourceNode.prototype.start;
        AudioBufferSourceNode.prototype.start=function(...args){
            const ret=start.apply(this,args);
            (window.__patinaAudioStates??=new Set()).add(this.context.state);
            if(this.context.state==='running' && this.buffer){
                let energy=0,peak=0;
                for(const v of this.buffer.getChannelData(0)){energy+=v*v;peak=Math.max(peak,Math.abs(v));}
                if(energy>0.0001){window.quarrySound.buffers++;window.quarrySound.energy+=energy;}
                window.quarrySound.peak=Math.max(window.quarrySound.peak,peak);
            }
            return ret;
        };
    }));
try{
    const line=async(test,after=0)=>{
        const until=Date.now()+20_000;
        while(Date.now()<until && !errors.length){
            const hit=logs.slice(after).find(x=>x.includes('quarry listener=')&&test(x));
            if(hit)return hit;
            await page.waitForTimeout(40);
        }
        throw Error('quarry state missing: '+logs.slice(-6)+' '+errors);
    };
    const walk=async(key,test)=>{
        const mark=logs.length;
        await page.keyboard.down(key);
        try{return await line(test,mark)}finally{await page.keyboard.up(key)}
    };
    const x=s=>+s.match(/listener=(\d+)/)[1], y=s=>+s.match(/listener=\d+,(\d+)/)[1];
    await line(s=>s.includes('state=Explore'));await canvas.click();await page.keyboard.press('Space');
    await page.keyboard.press('2');await line(s=>s.includes('state=Danger'));
    await walk('ArrowUp',s=>y(s)<=63);await walk('ArrowRight',s=>x(s)>=194);
    const wall=await walk('ArrowDown',s=>s.includes('blocked=true')&&y(s)>=72);
    await page.keyboard.press('Space');await page.keyboard.press('3');await page.keyboard.press('r');
    await line(s=>s.includes('state=Combat')&&s.includes('rain=true'));
    const cave=await walk('ArrowRight',s=>s.includes('room=0.95')&&s.includes('rain=true'));
    await read([0,145,360,20],p=>count(p,[238,224,196])>40,'cave');
    await waitForAudio(page,()=>window.quarrySound.buffers>=12);
    const sound=await page.evaluate(()=>window.quarrySound);assert.ok(sound.peak>0.02 && sound.peak<=1);
    assert.deepEqual(errors,[]);console.log(JSON.stringify({adapter:await adapter(),wall,cave,sound}));
}finally{await browser.close();}
