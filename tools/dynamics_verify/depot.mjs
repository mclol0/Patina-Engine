// Play the actual depot, read the presented framebuffer and verify a filtered cargo delivery.
import assert from 'node:assert/strict';
import {count,openGame} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,read,errors,adapter}=await openGame('dynamics_depot',[320,200],bundle,backend);
const vehicle=[245,181,56,255], cargo=[200,119,75,255], weighed=[92,225,161,255];
async function press(key){await page.keyboard.down(key);await page.waitForTimeout(100);await page.keyboard.up(key);}
try {
    const initial=await read([8,124,30,23],px=>count(px,vehicle)>12&&count(px,vehicle),'forklift');
    await read([44,102,46,45],px=>count(px,cargo)>70,'stack');
    const controls=[7,40,190,11];
    const initialHud=await read(controls,p=>p.some(x=>x===217)&&JSON.stringify(p),'ice-calm');
    await canvas.click({position:{x:30,y:80}});
    await press('i');await press('w');
    await read(controls,p=>JSON.stringify(p)!==initialHud,'dry-wind');
    await page.keyboard.down('ArrowRight');
    // Read a frame while the real character proxy is traversing the hinged span.
    const moved=await read([113,122,98,26],px=>count(px,vehicle)>10&&count(px,vehicle),'crossed-bridge');
    await press('Space');
    await read([209,91,105,60],px=>count(px,cargo)>18&&count(px,cargo),'cargo-on-east-dock');
    const scale=await read([216,39,104,13],px=>count(px,weighed)>20&&count(px,weighed),'weighed');
    await page.keyboard.up('ArrowRight');
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),vehiclePixelsInitially:initial,vehiclePixelsOnBridge:moved,weighedTextPixels:scale}));
} finally {await browser.close();}
