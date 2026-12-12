// A Web export of a destructible standing from a cooked structure file carries that file and
// stands it: the dollhouse's plaster pillars and timber floors are drawn piece by piece from
// its own art on the rock slab. Usage:
// node tools/export_verify/cooked.mjs <exported web dir> <webgpu|webgl2>
// Given a directory that is not an export (CI passes the built player), it reads the export's
// path from PATINA_COOKED_EXPORT or target/cooked-export-path.txt.
// The scene (build_scenes.py cooked) centres the camera on world (160, 130) and puts the
// house's foot at (160, 200), so the 160 x 141 house is on screen at (80, 19) and the slab's
// top at y 160. Breaking and settling are checked natively with --smoke-hit (README).
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {openGame, count} from '../browser_verify/game.mjs';

const PLASTER = [214, 186, 120];
const TIMBER = [96, 58, 34];
const ROCK = [92, 88, 84];

const [given, backend] = process.argv.slice(2);
const bundle = existsSync(given + '/assets/scene.json') ? given
    : (await readFile(process.env.PATINA_COOKED_EXPORT || 'target/cooked-export-path.txt', 'utf8')).trim();
const document = JSON.parse(await readFile(bundle + '/assets/scene.json', 'utf8'));
assert.ok(document.manifest.files['structures/dollhouse.structure.json'], 'the export carries the structure');
const files = {'/assets/scene.json': 'application/json'};
for (const path of Object.keys(document.manifest.files))
    files['/assets/' + path] = path.endsWith('.png') ? 'image/png'
        : path.endsWith('.json') ? 'application/json' : 'application/octet-stream';
const {browser, adapter, read, errors, logs} = await openGame(
    'authored_scene_destruction', [320, 180], bundle, backend, undefined, files);
try {
    const house = await read([80, 19, 160, 141], p => {
        const plaster = count(p, PLASTER), timber = count(p, TIMBER);
        // Only the pieces (pillars and floors) are drawn: the whole sprite would show about
        // 18,000 plaster pixels, so a structure that did not stand fails here.
        return plaster >= 1800 && plaster <= 6000 && timber >= 1500 && {plaster, timber};
    }, 'house-standing');
    const slab = await read([0, 162, 320, 12], p => {
        const rock = count(p, ROCK);
        return rock >= 3000 && {rock};
    }, 'slab-standing');
    assert.deepEqual(errors, []);
    assert.ok(!logs.some(l => /does not stand|does not load/.test(l)), 'every destructible stands');
    console.log(JSON.stringify({backend, adapter: await adapter(), house, slab}));
} catch (error) {
    console.error(logs.slice(-20));
    throw error;
} finally {
    await browser.close();
}
