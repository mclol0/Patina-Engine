// Verify layered PSD decoding (PackBits RLE, group folders, Multiply blend, hidden layer
// exclusion), live layer toggling, and Layout::PsdLayers per-layer animation clips in real
// Chromium on both WebGPU (primary) and WebGL2 (fallback).
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'psd_atelier',
    [320, 180],
    bundle,
    backend,
);

const BODY_RED = [210, 72, 64];
const SHADE_MULTIPLY = [105, 36, 32];
const HELMET_CYAN = [52, 188, 240];
const GUIDE_MAGENTA = [240, 48, 224];

try {
    // Left sprite at (96, 90) pivot (24, 24) => [72..120, 66..114]:
    //   Helmet [80..112, 68..84], Multiply shading [72..96, 90..114], Body exposed [98..118, 90..112].
    // Right sprite at (224, 90) pivot (24, 24) => [200..248, 66..114]:
    //   Initially playing extracted "Body" layer (solid BODY_RED).
    const initialHelmet = await read([82, 70, 28, 12], p => count(p, HELMET_CYAN) >= 280, 'psd-helmet-initial');
    const initialShade = await read([74, 92, 20, 20], p => count(p, SHADE_MULTIPLY) >= 300, 'psd-multiply-shade');
    const initialNoGuide = await read([72, 66, 48, 48], p => count(p, GUIDE_MAGENTA) === 0, 'psd-hidden-guide-excluded');
    const rightBody = await read([204, 70, 40, 40], p => count(p, BODY_RED) >= 1200, 'psd-layers-body-clip');

    // 1. Press Space: hides Armor/Helmet on the left composited sprite -> reveals BODY_RED underneath!
    await canvas.click();
    await page.keyboard.press('Space', {delay: 80});
    const helmetOff = await read([82, 70, 28, 12], p => count(p, BODY_RED) >= 280 && count(p, HELMET_CYAN) === 0, 'psd-helmet-toggled-off');

    // 2. Press ArrowRight: switches right Layout::PsdLayers AnimationPlayer to extracted "Helmet" layer!
    await page.keyboard.press('ArrowRight', {delay: 80});
    const rightHelmet = await read([210, 70, 28, 12], p => count(p, HELMET_CYAN) >= 280, 'psd-layers-helmet-clip');
    const rightBodyCleared = await read([204, 92, 40, 18], p => count(p, BODY_RED) === 0, 'psd-layers-body-cleared');

    // 3. Press G: toggles include_hidden on the left composited sprite -> magenta GuideGrid appears!
    await page.keyboard.press('KeyG', {delay: 80});
    const guideShown = await read([76, 70, 40, 40], p => count(p, GUIDE_MAGENTA) >= 1200, 'psd-hidden-guide-shown');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        initialHelmet,
        initialShade,
        initialNoGuide,
        rightBody,
        helmetOff,
        rightHelmet,
        rightBodyCleared,
        guideShown,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
