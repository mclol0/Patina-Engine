// Run a diagnostic export in Chromium and retain the renderer identity alongside the CPU gate.
import assert from 'node:assert/strict';
import {mkdir,writeFile} from 'node:fs/promises';
import {basename,resolve} from 'node:path';
import {openGame} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const name=basename(resolve(bundle));
let summary='no report';
// Hosted job logs and artifacts need repository admin rights; annotations are public, so failures name their cause there.
function annotate(error){
    if(process.env.GITHUB_ACTIONS!=='true')return;
    const text=`${error.message}\nreport: ${summary}`.replace(/%/g,'%25').replace(/\r/g,'').replace(/\n/g,'%0A');
    console.log(`::error title=${name} on ${backend}::${text.slice(0,4000)}`);
}
const {browser,canvas,logs,errors,adapter,page}=await openGame(name,[480,270],bundle,backend);
try{
    await canvas.click();
    const until=Date.now()+85000;
    let line;
    while(Date.now()<until && !errors.length){
        line=logs.find(s=>s.includes('PATINA_FRAME_BUDGET '));
        if(line)break;
        await page.waitForTimeout(150);
    }
    assert.deepEqual(errors,[]);
    assert.ok(line,'No completed frame budget capture: '+logs.slice(-3).join('\n'));
    const r=JSON.parse(line.slice(line.indexOf('PATINA_FRAME_BUDGET ')+'PATINA_FRAME_BUDGET '.length));
    r.browser={version:browser.version(),adapter:await adapter()};
    summary=JSON.stringify({adapter:r.browser.adapter,frame:r.cpu.frame,gpu_frame_ns:r.gpu_frame_ns,gpu_window:r.gpu_window,breaches:r.cpu.breaches});
    const dir=process.env.PATINA_BROWSER_ARTIFACTS||'target/performance-proof';
    await mkdir(dir,{recursive:true});await writeFile(resolve(dir,name+'-'+backend+'.json'),JSON.stringify(r,null,2)+'\n');
    assert.equal(r.scene,name);assert.equal(r.cpu.profile,'browser-'+backend);assert.ok(r.frame.draw_calls>0);
    if (r.gpu_timestamp_available) assert.ok(r.gpu_frame_ns>0, "GPU timestamp never completed");
    // A sparse window would turn the p95 into the maximum of a few samples, or let two fast samples pass.
    if (r.gpu_window) assert.ok(r.gpu_window.samples>=10,'too few completed GPU samples: '+JSON.stringify(r.gpu_window));
    if (r.gpu_window) assert.ok(r.gpu_window.p95_us<=r.gpu_window.limit_us,JSON.stringify(r.gpu_window));
    if (backend==="webgl2") assert.equal(r.gpu_frame_ns,null);
    assert.deepEqual(r.cpu.breaches,[]);console.log(JSON.stringify({scene:name,backend,frame:r.cpu.frame,adapter:r.browser.adapter}));
}catch(error){annotate(error);throw error;}
finally{await browser.close();}
