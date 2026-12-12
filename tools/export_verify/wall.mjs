// A Web export of a destructible wall runs with the destruction player: the wall stands drawn
// brick by brick from its own art on the rock slab, also drawn from its own art. Usage:
// node tools/export_verify/wall.mjs <exported web dir> <webgpu|webgl2>
// Given a directory that is not an export (CI passes the built player), it reads the export's
// path from PATINA_WALL_EXPORT or target/wall-export-path.txt.
// The scene (build_scenes.py wall) puts the wall's foot centre at world (160, 120) and the
// camera on it, so the 128 x 64 wall is on screen at (96, 26) and the slab's top at y 90.
// Nothing in a plain exported game hits the wall; breaking and settling are checked natively
// with --smoke-hit (README).
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {openGame, count} from '../browser_verify/game.mjs';

const BRICK = [178, 74, 52];
const MORTAR = [214, 204, 180];
const ROCK = [92, 88, 84];

const [given, backend] = process.argv.slice(2);
const bundle = existsSync(given + '/assets/scene.json') ? given
    : (await readFile(process.env.PATINA_WALL_EXPORT || 'target/wall-export-path.txt', 'utf8')).trim();
const document = JSON.parse(await readFile(bundle + '/assets/scene.json', 'utf8'));
const files = {'/assets/scene.json': 'application/json'};
for (const path of Object.keys(document.manifest.files))
    files['/assets/' + path] = path.endsWith('.png') ? 'image/png' : 'application/octet-stream';
const {browser, adapter, read, errors, logs} = await openGame(
    'authored_scene_destruction', [320, 180], bundle, backend, undefined, files);
try {
    const wall = await read([96, 26, 128, 64], p => {
        const bricks = count(p, BRICK), mortar = count(p, MORTAR);
        return bricks >= 4000 && mortar >= 1000 && {bricks, mortar};
    }, 'wall-standing');
    const slab = await read([0, 92, 320, 12], p => {
        const rock = count(p, ROCK);
        return rock >= 3000 && {rock};
    }, 'slab-standing');
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({backend, adapter: await adapter(), wall, slab}));
} catch (error) {
    console.error(logs.slice(-20));
    throw error;
} finally {
    await browser.close();
}
