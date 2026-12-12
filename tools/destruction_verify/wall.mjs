// Verify side-view destruction in a real browser on WebGPU (primary) and WebGL2 (fallback):
// the brick wall is drawn brick by brick from its own art, Space sets off the charge, the
// bricks it breaks loose are thrown clear onto the ground, and the hole stays open.
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'breaking_wall',
    [320, 200],
    bundle,
    backend,
);

const BRICK = [178, 74, 52];
const MORTAR = [214, 204, 180];
// The wall art is 128 by 64 pixels at (96, 96); the charge sits in its left end.
const WALL = [96, 96, 128, 64];
const LEFT_GROUND = [0, 120, 94, 40];
const HOLE = [96, 104, 40, 48];

try {
    const wall = await read(WALL, p => {
        const bricks = count(p, BRICK), mortar = count(p, MORTAR);
        return bricks >= 6000 && mortar >= 1000 && {bricks, mortar};
    }, 'wall-standing');
    const clear = await read(LEFT_GROUND, p => count(p, BRICK) === 0 && {bricks: 0}, 'ground-clear');
    const hole = await read(HOLE, p => {
        const bricks = count(p, BRICK);
        return bricks >= 1400 && {bricks};
    }, 'charge-site-whole');

    await canvas.click();
    await page.keyboard.press('Space', {delay: 80});

    const thrown = await read(LEFT_GROUND, p => {
        const bricks = count(p, BRICK);
        return bricks >= 300 && {bricks};
    }, 'rubble-thrown');
    // The engine's blast push throws the bricks freed left of the charge clear; those freed to
    // its right are pushed into the standing wall and settle in the breach, so about a third
    // of the charge site's brick goes (0.63 of it remains, measured natively).
    const opened = await read(HOLE, p => {
        const bricks = count(p, BRICK);
        return bricks <= hole.bricks * 0.7 && {bricks};
    }, 'hole-open');
    // The rest of the wall still stands.
    const standing = await read([160, 96, 64, 64], p => {
        const bricks = count(p, BRICK);
        return bricks >= 3000 && {bricks};
    }, 'wall-right-standing');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        wall,
        clear,
        hole,
        thrown,
        opened,
        standing,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
