import assert from 'node:assert/strict';
import {openGame} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const files = {'/assets/ink.material.json': 'application/json', '/assets/ink.wgsl': 'text/plain'};
const {page, browser, read, adapter, errors} = await openGame('dye_house', [320, 184], bundle, backend, undefined, files);
const source = [240, 208, 160];
const thread = [85, 70, 62];
const wall = [47, 53, 55];

async function press(key) {
    await page.keyboard.down(key);
    await page.waitForTimeout(100);
    await page.keyboard.up(key);
}

async function swatches(name, factor, mirrored) {
    const dyed = rgb => rgb.map((n, i) => Math.round(n * factor[i]));
    const looseFiber = rgb => rgb.map((n, i) => Math.round((n * 128 + wall[i] * 127) / 255));
    const pins = [
        [70, 58, source], [71, 58, thread],
        [209, 58, dyed(mirrored ? source : thread)], [244, 58, dyed(mirrored ? thread : source)],
        [52, 117, source], [68, 117, dyed(source)],
        [70, 85, looseFiber(source)], [208, 85, looseFiber(dyed(source))],
    ];
    await read([0, 0, 320, 184], pixels => pins.every(([x, y, expected]) =>
        expected.every((value, channel) => Math.abs(value - pixels[(y * 320 + x) * 4 + channel]) <= 1)
    ), name);
}
try {
    await swatches('ochre', [1, 0.5, 0.25], false);
    await press('2');
    await swatches('teal', [0.25, 0.75, 1], false);
    await press('m');
    await swatches('mirrored', [0.25, 0.75, 1], true);
    await press('m');
    await press('0');
    await swatches('original', [1, 1, 1], false);
    const paths = await page.evaluate(() => performance.getEntriesByType('resource').map(e => new URL(e.name).pathname));
    for (const path of Object.keys(files)) assert.ok(paths.includes(path), path);
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({backend, adapter: await adapter(), modes: 4, pins: 8, fractionalAlpha: 128}));
} finally {
    await browser.close();
}
