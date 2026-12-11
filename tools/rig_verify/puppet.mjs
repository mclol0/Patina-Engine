// Verify 2D skeletal bones, analytic 2-bone IK reach, linear-blend skinned cloak, and live sprite
// swapping in real Chromium on both WebGPU (primary) and WebGL2 (fallback).
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'puppet_workshop',
    [320, 180],
    bundle,
    backend,
);

const CLOAK = [194, 66, 87];
const LANTERN = [250, 189, 61];
const BANNER = [56, 224, 163];

try {
    // 1. Initial pose: crimson linear-blend skinned cloak left of torso + amber lantern at (184, 96).
    const cloakInitial = await read([118, 86, 36, 46], p => count(p, CLOAK) >= 50, 'skinned-cloak');
    const lanternInitial = await read([174, 86, 28, 24], p => count(p, LANTERN) >= 40, 'ik-lantern-initial');

    // 2. Raise the 2-bone IK target to its upper clamp (184, 72): amber lantern arrives in [174..202, 60..84]
    //    and clears the lower region [176..196, 94..108].
    await canvas.click();
    await page.keyboard.down('ArrowUp');
    // Keep the key held until the lantern has fully left the lower region; releasing as soon as it
    // enters the upper region can stop it mid-travel on browsers with longer present latency.
    const lanternRaised = await read([174, 60, 28, 26], p => count(p, LANTERN) >= 40, 'ik-lantern-raised');
    const lowerCleared = await read([176, 94, 20, 14], p => count(p, LANTERN) === 0, 'ik-lower-cleared');
    await page.keyboard.up('ArrowUp');

    // 3. Press Space to live-swap tool slot from amber lantern -> emerald banner.
    await page.keyboard.press('Space', {delay: 80});
    const bannerSwapped = await read([174, 60, 28, 26], p => count(p, BANNER) >= 40, 'sprite-swap-banner');
    const lanternGone = await read([174, 60, 28, 26], p => count(p, LANTERN) === 0, 'sprite-swap-cleared');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        cloakInitial,
        lanternInitial,
        lanternRaised,
        lowerCleared,
        bannerSwapped,
        lanternGone,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
