// A Web export where a script breaks a destructible: the player presses E beside the brick
// wall, the wall's script (patina.destruction_damage) hits it with 60,000 J of explosive, and
// the wall breaks on screen, drawn from its own art. Usage:
// node tools/export_verify/scripthit.mjs <exported web dir> <webgpu|webgl2>
// Given a directory that is not an export (CI passes the built player), it reads the export's
// path from PATINA_SCRIPTHIT_EXPORT or target/scripthit-export-path.txt.
// The scene (build_scenes.py scripthit) clamps the camera so the 128 x 64 wall is on screen at
// (96, 28); the player stands in front of its lower middle. Checked: the wall standing whole
// before E; after it, the game's report of the landed hit, a hole in the wall's upper half
// (the player is not there), the lower wall beside the player still standing, and bricks
// thrown outside the wall's outline.
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {openGame, count} from '../browser_verify/game.mjs';

const BRICK = [178, 74, 52];
const MORTAR = [214, 204, 180];
const WALL = [96, 28, 128, 64];

const [given, backend] = process.argv.slice(2);
const bundle = existsSync(given + '/assets/scene.json') ? given
    : (await readFile(process.env.PATINA_SCRIPTHIT_EXPORT || 'target/scripthit-export-path.txt', 'utf8')).trim();
const document = JSON.parse(await readFile(bundle + '/assets/scene.json', 'utf8'));
assert.ok(document.scripts['behaviors/wall.pscript'].includes('patina.destruction_damage'));
const files = {'/assets/scene.json': 'application/json'};
for (const path of Object.keys(document.manifest.files))
    files['/assets/' + path] = path.endsWith('.png') ? 'image/png' : 'application/octet-stream';
const {browser, page, canvas, adapter, read, errors, logs} = await openGame(
    'authored_scene_destruction', [320, 180], bundle, backend, undefined, files);

// Brick and mortar pixels in the whole frame: inside the upper half of the wall's outline,
// inside the lower band left of the player, and outside the outline.
function measure(p) {
    let upper = 0, lower = 0, outside = 0;
    for (let i = 0; i < p.length; i += 4) {
        const wall = [BRICK, MORTAR].some(c => c.every((v, k) => Math.abs(v - p[i + k]) <= 2));
        if (!wall) continue;
        const j = i / 4, x = j % 320, y = Math.floor(j / 320);
        const inside = x >= WALL[0] && x < WALL[0] + WALL[2] && y >= WALL[1] && y < WALL[1] + WALL[3];
        if (!inside) outside += BRICK.every((v, k) => Math.abs(v - p[i + k]) <= 2);
        else if (y < WALL[1] + 32) upper++;
        else if (x < 140) lower++;
    }
    return {upper, lower, outside};
}
const damage = () => logs.filter(l => l.includes('PATINA_DESTRUCTION_DAMAGE'));
try {
    // 128 x 32 upper half, all brick or mortar; the 44 x 32 band left of the player too.
    const before = await read([0, 0, 320, 180], p => {
        const m = measure(p), bricks = count(p, BRICK);
        return m.upper >= 4000 && m.lower >= 1350 && bricks >= 4000 && {...m, bricks};
    }, 'wall-standing');
    assert.deepEqual(damage(), [], 'nothing hits the wall before E');
    await canvas.click();
    await page.keyboard.press('e');
    const after = await read([0, 0, 320, 180], p => {
        const m = measure(p);
        return damage().length > 0 && m.upper <= before.upper - 300 && m.outside >= 20
            && m.lower >= before.lower * 0.8 && m;
    }, 'wall-broken');
    const [line] = damage();
    assert.match(line, /landed entity=1 at=160,168 kind=explosive amount=60000 tick=\d+ broke=[1-9]/);
    assert.equal(damage().length, 1, 'one E, one hit');
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({backend, adapter: await adapter(), before, after, line}));
} catch (error) {
    console.error(logs.slice(-20));
    throw error;
} finally {
    await browser.close();
}
