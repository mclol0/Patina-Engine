// Exercise normal playback with real WebAudio, scrub backwards, skip required signals,
// switch subtitle locale and compare GPU-presented state at identical fixed ticks.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {openGame} from '../browser_verify/game.mjs';
import {waitForAudio} from '../browser_verify/engines.mjs';
const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,logs,errors,read,adapter}=await openGame('gate_intro',[370,192],bundle,backend,
    page=>page.addInitScript(()=>{
        window.gateAudio={peak:0,buffers:0};
        const start=AudioBufferSourceNode.prototype.start;
        AudioBufferSourceNode.prototype.start=function(...args){
            const ret=start.apply(this,args);
            (window.__patinaAudioStates??=new Set()).add(this.context.state);
            if(this.context.state==='running' && this.buffer){
                const samples=this.buffer.getChannelData(0);
                let squares=0;
                for(const sample of samples)squares+=sample*sample;
                const rms=Math.sqrt(squares/samples.length);
                if(rms>0.003)window.gateAudio.buffers++;
                window.gateAudio.peak=Math.max(window.gateAudio.peak,rms);
            }
            return ret;
        };
    }));
try {
    async function lineAfter(fragment,index=0,seconds=15){
        const deadline=Date.now()+seconds*1000;
        while(!logs.slice(index).some(line=>line.includes(fragment))){
            if(errors.length || Date.now()>deadline)throw Error('Missing '+fragment+': '+[...errors,...logs].join('\n'));
            await page.waitForTimeout(50);
        }
        await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))));
    }
    const digest=pixels=>createHash('sha256').update(Buffer.from(pixels)).digest('hex');
    const world=(label,expected)=>read([0,20,370,121],p=>{
        const hash=digest(p);
        return (!expected||hash===expected)&&hash;
    },label);
    await lineAfter('gate-intro frame=0 playing=false');
    const gpu=await adapter();
    await canvas.click({position:{x:10,y:10}});
    await page.keyboard.press('Space',{delay:110});
    await lineAfter('gate-intro audio=gate-bell tick=90');
    await waitForAudio(page,()=>gateAudio.peak>.03,30_000);
    // Clicking the exact midpoint of the scrub bar selects tick 900.
    await canvas.click({position:{x:370,y:348},delay:110});
    await lineAfter('gate-intro frame=900 playing=false');
    const midpoint=await world('midpoint');
    const index=logs.length;
    await page.keyboard.press('r',{delay:110});
    await lineAfter('gate-intro frame=1800 playing=false unlocked=true complete=true',index,55);
    const completed=await world('played');
    assert.deepEqual(logs.slice(index).map(line=>line.match(/gate-intro audio=([\w-]+) tick=(\d+)/)?.slice(1)).filter(Boolean),
        [['gate-bell','90'],['stone-step','610'],['gate-bell','1030'],['gate-latch','1570']]);
    const again=logs.length;
    await canvas.click({position:{x:370,y:348},delay:110});
    await lineAfter('gate-intro frame=900 playing=false unlocked=false complete=false',again);
    await world('scrubbed',midpoint);
    // A shot with localized text and rain. Click arithmetic uses 6px side insets.
    await canvas.click({position:{x:290,y:348},delay:110});
    await lineAfter('lang=en subtitle=Warden: The river belongs to the storm.');
    await read([5,159,355,10],p=>p.some((v,i)=>i%4===0&&v>190),'warning');
    await page.keyboard.press('l',{delay:110});
    await lineAfter('lang=de subtitle=Wache: Der Fluss gehorcht dem Sturm.');
    await read([5,159,355,10],p=>p.some((v,i)=>i%4===0&&v>190),'translated');
    const beforeSkip=logs.length;
    await page.keyboard.press('s',{delay:110});
    await lineAfter('gate-intro frame=1800 playing=false unlocked=true complete=true',beforeSkip);
    assert.ok(logs.slice(beforeSkip).some(l=>l.includes('script=gate.unlock')));
    assert.ok(logs.slice(beforeSkip).some(l=>l.includes('script=intro.complete')));
    assert.ok(!logs.slice(beforeSkip).some(l=>l.includes('gate-intro audio=')));
    await world('skipped',completed);
    const audio=await page.evaluate(()=>gateAudio);
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:gpu,ticks:1800,worldAt900:midpoint,worldAtEnd:completed,audio}));
} finally {await browser.close();}
