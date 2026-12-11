// Verify 2D atomic SortingGroup and multi-channel hardware stencil SpriteMask on Chromium WebGPU & WebGL2.
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'sprite_masks',
    [320, 180],
    bundle,
    backend,
);

const TEAL = [36, 176, 168];
const CROWN = [248, 224, 64];
const CRIMSON = [232, 48, 64];
const COBALT = [48, 96, 224];
const EMERALD = [48, 224, 108];

try {
    // 1. Initial frame:
    //    - Left side: SortingGroup root at y=78 < pillar y=84 -> crown (y=90) stays behind teal pillar!
    const behindPillar = await read([74, 92, 12, 12], p => count(p, TEAL) >= 120, 'group-behind-pillar');
    //    - Right side: channel 0 diamond mask centered at (220, 90) reveals CRIMSON inside and COBALT outside.
    const insideMask0 = await read([214, 84, 12, 12], p => count(p, CRIMSON) >= 120, 'mask0-inside-crimson');
    const outsideMask0 = await read([182, 56, 12, 12], p => count(p, COBALT) >= 120, 'mask0-outside-cobalt');
    //    - Mid-fringe of diamond mask (alpha=96 <= cutoff 0.5) must show COBALT, not CRIMSON.
    const fringeCutoff = await read([238, 88, 4, 4], p => count(p, COBALT) >= 12, 'mask0-fringe-cutoff');
    //    - Independent channel 1 indexed mask at (264..280, 118..134) reveals EMERALD.
    const insideMask1 = await read([268, 122, 8, 8], p => count(p, EMERALD) >= 60, 'mask1-indexed-emerald');

    // 2. Walk SortingGroup root down to its y=94 clamp (past pillar y=84) -> entire group flips
    //    atomically in front of the pillar, placing CROWN across [74..86, 110..122] even on slow runners!
    await canvas.click();
    await page.keyboard.down('ArrowDown');
    const frontOfPillar = await read([74, 110, 12, 12], p => count(p, CROWN) >= 120, 'group-front-of-pillar');
    await page.keyboard.up('ArrowDown');

    // 3. Slide channel 0 diamond mask right to its x=224 clamp (center 248, 90) -> [242..254, 84..96]
    //    is fully inside the solid diamond (CRIMSON) while [206..214, 84..92] is uncovered (COBALT).
    await page.keyboard.down('ArrowRight');
    const shiftedCrimson = await read([242, 84, 12, 12], p => count(p, CRIMSON) >= 120, 'mask0-shifted-crimson');
    await page.keyboard.up('ArrowRight');
    const uncoveredCobalt = await read([206, 84, 8, 8], p => count(p, COBALT) >= 50, 'mask0-uncovered-cobalt');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        behindPillar,
        frontOfPillar,
        insideMask0,
        outsideMask0,
        fringeCutoff,
        insideMask1,
        shiftedCrimson,
        uncoveredCobalt,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
