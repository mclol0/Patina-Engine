// Exercise the standard browser input entry point with two independently controlled devices.
// The actuator records browser API calls. Measurements of the physical motors require hardware.
import assert from 'node:assert/strict';
import {openGame,count} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const {page,browser,canvas,read,adapter,errors}=await openGame('signal_ferry',[380,196],bundle,backend,async page=>{
    await page.addInitScript(()=>{
        const pads=[],motors=[];
        const shape=(prototype,props)=>Object.defineProperties(Object.create(prototype),Object.fromEntries(Object.entries(props).map(([key,value])=>[key,{value,writable:true}])));
        window.ferryTest={
            add(index,name){
                pads[index]=shape(Gamepad.prototype,{id:name,index,connected:true,axes:[0,0,0,0],buttons:Array.from({length:17},()=>shape(GamepadButton.prototype,{pressed:false,value:0})),vibrationActuator:{
                    async playEffect(type,o){motors.push({index,type,...o});return 'complete';},
                    async reset(){motors.push({index,type:'reset'});return 'complete';}
                }});
            },
            button(index,key,v){pads[index].buttons[key].pressed=v;},
            remove(index){pads[index]=null;},
            axis(index,x){pads[index].axes[0]=x;},
            motors,
        };
        Object.defineProperty(navigator,'getGamepads',{value:()=>pads});
    });
});
const hulls=[[241,165,88],[114,209,171],[241,120,143]];
const frames=n=>page.evaluate(count=>new Promise(resolve=>{
    const step=left=>left<=0?resolve():requestAnimationFrame(()=>step(left-1));
    step(count);
}),n);
async function press(id,b){
    await page.evaluate(([i,k])=>window.ferryTest.button(i,k,true),[id,b]);
    await frames(4);await page.waitForTimeout(180);
    await page.evaluate(([i,k])=>window.ferryTest.button(i,k,false),[id,b]);
    await frames(3);await page.waitForTimeout(150);
}
const boat=(i,x,y,width,label)=>read([x,y,width,13],pixels=>count(pixels,hulls[i])>=40,label);
try{
    await read([0,0,380,24],p=>count(p,[244,232,202])>90,'open');
    await canvas.click();await page.keyboard.press('Enter');await boat(0,78,61,36,'keyboard');
    await page.evaluate(()=>{ferryTest.add(0,'Xbox Controller');ferryTest.add(1,'DualSense');});
    await press(0,9);await press(1,9);
    await boat(1,90,78,36,'pad-one');await boat(2,105,95,36,'pad-two');
    await page.evaluate(()=>new Promise(resolve=>{
        ferryTest.axis(0,1);
        let prev=performance.now(),simMs=0;
        const step=now=>{
            simMs+=Math.min(250,Math.max(0,now-prev));
            prev=now;
            if(simMs>=800){ferryTest.axis(0,0);resolve();return;}
            requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
    }));
    await frames(2);
    await boat(1,145,78,120,'independent-move');
    await boat(2,105,95,36,'idle-partner');
    await press(1,0);await page.waitForFunction(()=>ferryTest.motors.some(x=>x.index===1&&x.type==='dual-rumble'&&x.weakMagnitude>.45));
    assert.ok(await page.evaluate(()=>!ferryTest.motors.some(e=>e.index===0&&e.type==='dual-rumble')));
    await page.keyboard.press('3');await frames(4);await page.waitForTimeout(350);
    const old=await page.evaluate(()=>ferryTest.motors.length);await press(1,0);
    assert.deepEqual(await page.evaluate(n=>ferryTest.motors.slice(n).filter(e=>e.index===1&&e.type==='dual-rumble'),old),[]);
    await page.evaluate(()=>ferryTest.remove(0));await read([132,77,150,17],p=>count(p,hulls[1])===0,'unplugged');
    await page.evaluate(()=>ferryTest.add(3,'Xbox Controller'));await boat(1,140,78,135,'rejoined');
    await press(3,8);await read([122,77,165,17],p=>count(p,hulls[1])===0,'left');
    assert.deepEqual(errors,[]);console.log(JSON.stringify({adapter:await adapter(),signals:await page.evaluate(()=>ferryTest.motors.length),players:3}));
}finally{await browser.close();}
