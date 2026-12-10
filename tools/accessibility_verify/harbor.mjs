// Exercise Chromium's real IME composition protocol, OS accessibility tree and keyboard focus.
import assert from 'node:assert/strict';
import {mkdir,writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {openGame,count} from '../browser_verify/game.mjs';
const [bundle,backend]=process.argv.slice(2);
const game=await openGame('harbor_menu',[320,180],bundle,backend);
try {
    const {page}=game;
    const cdp=await page.context().newCDPSession(page);
    const entry=page.getByRole('textbox',{name:'Sailor name'});
    const roleButton=name=>page.getByRole('button',{name,exact:true});
    await entry.waitFor({state:'attached'});
    await entry.focus();
    await page.keyboard.press('End');
    await cdp.send('Input.imeSetComposition',{text:'か',selectionStart:1,selectionEnd:1});
    assert.equal(await entry.inputValue(),'Ariか');
    await cdp.send('Input.imeSetComposition',{text:'海',selectionStart:1,selectionEnd:1});
    await cdp.send('Input.insertText',{text:'海'});
    assert.equal(await entry.inputValue(),'Ari海');
    await page.keyboard.press('Tab');
    const speak=roleButton('Speak to the ferryman');
    assert.ok(await speak.evaluate(el=>document.activeElement===el));
    await page.keyboard.press('Enter');
    const back=roleButton('Return to office');
    await back.waitFor({state:'attached'});
    const tree=await cdp.send('Accessibility.getFullAXTree');
    const names=tree.nodes.filter(node=>!node.ignored).map(node=>[node.role?.value,node.name?.value,node.value?.value]);
    assert.ok(names.some(([role,name])=>role==='button' && name==='Return to office'));
    for (const caption of ['Harbor bell: Two bells ring.','Ferryman: The tide is turning.']){
        assert.ok(names.some(([,name])=>name===caption), 'missing announced text '+caption);
    }
    await game.read([0,0,320,180], pixels=>count(pixels,[252,244,222])>30 && count(pixels,[31,42,59])>800,'dialogue');
    await page.waitForFunction(()=>document.activeElement?.getAttribute('aria-label')==='Return to office');
    await page.keyboard.press('Enter');
    await entry.waitFor({state:'attached'});
    assert.equal(await entry.inputValue(),'Ari海','returning to the menu must restore the committed name exactly once');
    assert.deepEqual(game.errors,[]);
    const receipt={backend,adapter:await game.adapter(),committedName:await entry.inputValue(),dialogue:names};
    if(process.env.PATINA_BROWSER_ARTIFACTS){
        await mkdir(process.env.PATINA_BROWSER_ARTIFACTS,{recursive:true});
        await writeFile(resolve(process.env.PATINA_BROWSER_ARTIFACTS,'harbor-'+backend+'-accessibility.json'),JSON.stringify(receipt,null,2)+'\n');
    }
    console.log(JSON.stringify(receipt));
}finally{await game.browser.close();}
