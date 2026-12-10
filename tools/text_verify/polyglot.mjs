// Drive the real lending counter through its canvas and the browser's native composition API.
import assert from 'node:assert/strict';
import {openGame} from '../browser_verify/game.mjs';

const [bundle,backend]=process.argv.slice(2);
const {browser,page,canvas,read,adapter,errors}=await openGame('polyglot_menu',[560,400],bundle,backend);
const text = {
    en:{title:'Library',name:'Name',welcome:'Welcome to the library.',language:'English',loan:'Here is your book, 東京.'},
    ja:{title:'図書館',name:'名前',welcome:'こんにちは。図書館へようこそ。',language:'日本語',loan:'東京さん、どうぞ。'},
    ar:{title:'المكتبة',name:'الاسم',welcome:'أهلاً بك في المكتبة.',language:'العربية',loan:'تفضّل كتابك، 東京.'},
};
function bounds(pixels,w,h,predicate) {
    let left=w,right=-1,top=h,bottom=-1,count=0;
    for(let y=0;y<h;y++)for(let x=0;x<w;x++){
        const i=(y*w+x)*4;
        if(predicate(...pixels.slice(i,i+3))){
            count++;left=Math.min(left,x);right=Math.max(right,x);top=Math.min(top,y);bottom=Math.max(bottom,y);
        }
    }
    return {count,height:bottom-top+1,width:right-left+1,left,right,top,bottom};
}
const ink=(r,g,b)=>r<130&&g>r&&g>b;
const clean=s=>s.replace(/[\u2066-\u2069]/gu,'');
async function click(x,y) {
    const r=await canvas.boundingBox();
    await page.mouse.move(r.x+x*r.width/560,r.y+y*r.height/400);
    await page.mouse.down();
    await page.waitForTimeout(80);
    await page.mouse.up();
}
async function setScale(rtl,percent){
    await click(rtl?160:390,345);
    await page.waitForFunction(p=>Array.from(document.querySelectorAll('button')).some(e=>e.getAttribute('aria-label')?.replace(/[٠-٩]/g,d=>String('٠١٢٣٤٥٦٧٨٩'.indexOf(d))).includes(String(p))),percent);
}
async function line(expected) {
    await page.waitForFunction(value=>document.querySelector('[role=status]')?.textContent.replace(/[\u2066-\u2069]/gu,'')===value,expected);
}
async function title(locale,scale) {
    const rtl=locale==='ar',box=rtl?[150,27,366,80]:[44,27,370,80];
    await page.getByText(text[locale].title,{exact:true}).first().waitFor({state:'attached'});
    const result=await read(box,pixels=>{
        const stats=bounds(pixels,box[2],box[3],ink);
        return stats.height>(scale===2?34:14)&&stats.top>0&&stats.bottom<box[3]-1&&stats;
    },locale+'-'+scale+'00');
    assert.ok(rtl?result.right>box[2]-16:result.left<10,'localized heading follows the logical start');
    return result;
}
async function primary(locale,scale) {
    const rtl=locale==='ar',box=[rtl?44:336,246,180,46];
    return read(box,pixels=>{
        const painted=bounds(pixels,box[2],box[3],(r,g,b)=>r>205&&g>205&&b>205);
        return painted.count>40&&painted.height>(scale===2?15:6)&&painted.left>1&&painted.right<178&&painted.top>0&&painted.bottom<45&&painted;
    },locale+'-borrow-'+scale+'00');
}
try {
    const proof={};
    for (const locale of ['en','ja','ar']){
        await line(text[locale].welcome);
        const rtl=locale==='ar';
        const field=page.getByRole('textbox',{name:text[locale].name,exact:true});
        await field.waitFor({state:'attached'});
        const small=await title(locale,1),smallButton=await primary(locale,1);
        await setScale(rtl,200);
        const large=await title(locale,2),largeButton=await primary(locale,2);
        assert.ok(large.height>=small.height*1.65&&large.width>small.width*1.7,'world sign reaches 200%');
        assert.ok(largeButton.height>smallButton.height*1.55,'retained control reaches 200%');
        // No title, wrapped dialogue, caption or focus border may intrude on the line below the dialogue.
        await read([44,204,472,1],p=>!p.some((_,i)=>i%4===0&&ink(...p.slice(i,i+3))),'dialogue-clear-'+locale);
        proof[locale]={world100:small,world200:large,button100:smallButton,button200:largeButton};
        await setScale(rtl,100);
        if(locale!=='ar')await click(135,345);
    }
    const field=page.getByRole('textbox',{name:text.ar.name});
    await field.focus();
    await page.keyboard.press('Control+a');
    const session=await page.context().newCDPSession(page);
    await session.send('Input.imeSetComposition',{text:'東京',selectionStart:2,selectionEnd:2});
    await page.waitForFunction(()=>document.querySelector('[role=textbox]').value==='東京');
    await read([244,248,258,42],p=>bounds(p,258,42,ink).count>45,'ime-preedit');
    await session.send('Input.insertText',{text:'東京'});
    await click(130,267);
    await line(text.ar.loan);
    await click(395,345);
    await line(text.en.loan);
    await click(135,345);
    await line(text.ja.loan);
    assert.equal(clean(await page.getByRole('status').textContent()),text.ja.loan);
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({backend,adapter:await adapter(),proof,composition:'東京'}));
}finally{await browser.close();}
