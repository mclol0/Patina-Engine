// Verify 2D spline terrain fill mesh, grassy top-edge cap ribbon, smooth surface traversal, and
// live crest sculpting in real Chromium on both WebGPU (primary) and WebGL2 (fallback).
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'rolling_ridge',
    [320, 180],
    bundle,
    backend,
);

const FILL_BROWN = [107, 74, 51];
const CAP_GREEN = [61, 184, 97];
const ROVER_AMBER = [248, 178, 56];

try {
    // 1. Initial scene: soil fill below crest, green grass cap across crest (y~92..102),
    //    and amber rover resting on the left slope near x=90.
    const fillInitial = await read([130, 114, 60, 44], p => count(p, FILL_BROWN) >= 1200, 'spline-fill-initial');
    const capInitial = await read([136, 90, 48, 16], p => count(p, CAP_GREEN) >= 240, 'spline-cap-initial');
    const roverInitial = await read([78, 102, 24, 24], p => count(p, ROVER_AMBER) >= 80, 'rover-initial-slope');

    // 2. Hold ArrowRight so the rover climbs the smooth Catmull-Rom hill to its crest clamp (x=160, y~82..92).
    await canvas.click();
    await page.keyboard.down('ArrowRight');
    const roverCrest = await read([148, 76, 24, 22], p => count(p, ROVER_AMBER) >= 80, 'rover-climbed-crest');
    await page.keyboard.up('ArrowRight');
    const slopeCleared = await read([78, 102, 24, 24], p => count(p, ROVER_AMBER) === 0, 'rover-left-slope');

    // 3. Press Space to sculpt the central spline crest upward (-18 -> -46):
    //    both the green grass cap (y~64..74) and the rover riding on it (y~54..64) rise live!
    await page.keyboard.press('Space', {delay: 80});
    const capRaised = await read([144, 62, 32, 16], p => count(p, CAP_GREEN) >= 160, 'spline-cap-raised');
    const roverRaised = await read([148, 48, 24, 22], p => count(p, ROVER_AMBER) >= 80, 'rover-lifted-with-crest');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        fillInitial,
        capInitial,
        roverInitial,
        roverCrest,
        slopeCleared,
        capRaised,
        roverRaised,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
