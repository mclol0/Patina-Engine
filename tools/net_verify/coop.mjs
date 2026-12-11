// Verify authoritative 2D replication, server-side OwnerOnly interest filtering (security
// boundary), jittery-network movement replication across two live viewports, and in-browser
// Rollback/Lockstep/Rewind/Shard verification on Chromium WebGPU (primary) and WebGL2 (fallback).
import assert from 'node:assert/strict';
import {openGame, count} from '../browser_verify/game.mjs';

const [bundle, backend] = process.argv.slice(2);
const {page, browser, canvas, read, adapter, errors, logs} = await openGame(
    'coop_relay',
    [320, 180],
    bundle,
    backend,
);

const HERO1_CYAN = [52, 188, 240];
const HERO2_CORAL = [236, 96, 82];
const SECRET_GOLD = [248, 206, 54];
const BADGE_GREEN = [64, 224, 112];

try {
    // 1. Initial state replicated over WifiJitter to both Client 1 (left) and Client 2 (right):
    //    Hero 1 at (-24, 0) => left (56, 90), right (216, 90).
    //    Hero 2 at (+24, 0) => left (104, 90), right (264, 90).
    const c1Hero1Initial = await read([48, 82, 16, 16], p => count(p, HERO1_CYAN) >= 180, 'coop-c1-hero1-initial');
    const c2Hero1Initial = await read([208, 82, 16, 16], p => count(p, HERO1_CYAN) >= 180, 'coop-c2-hero1-initial');
    const c1Hero2 = await read([96, 82, 16, 16], p => count(p, HERO2_CORAL) >= 180, 'coop-c1-hero2');
    const c2Hero2 = await read([256, 82, 16, 16], p => count(p, HERO2_CORAL) >= 180, 'coop-c2-hero2');

    // 2. Interest-management security boundary: Gold OwnerOnly(Player 1) treasure at (0, -36)
    //    renders on Client 1 (80, 54) and is COMPLETELY ABSENT on Client 2 (240, 54).
    const c1SecretVisible = await read([72, 46, 16, 16], p => count(p, SECRET_GOLD) >= 180, 'coop-c1-owner-secret-visible');
    const c2SecretAbsent = await read([224, 38, 32, 32], p => count(p, SECRET_GOLD) === 0, 'coop-c2-owner-secret-absent');

    // 3. Press Space: Player 1 sends a 10-tick movement burst over WifiJitter -> Hero 1 moves
    //    right on Client 1 AND replicates authoritatively across the jittery link to Client 2!
    await canvas.click();
    await page.keyboard.press('Space', {delay: 80});
    const c1Hero1Moved = await read([68, 80, 32, 20], p => count(p, HERO1_CYAN) >= 180, 'coop-c1-hero1-moved');
    const c2Hero1Moved = await read([228, 80, 32, 20], p => count(p, HERO1_CYAN) >= 180, 'coop-c2-hero1-replicated');
    const c2StartCleared = await read([208, 82, 14, 16], p => count(p, HERO1_CYAN) === 0, 'coop-c2-start-cleared');

    // 4. Press KeyM: executes deterministic Rollback + Lockstep + Rewind + Shard check inside
    //    browser Wasm and lights the top-center status badge bright green.
    await page.keyboard.press('KeyM', {delay: 80});
    const modesPassed = await read([148, 12, 24, 12], p => count(p, BADGE_GREEN) >= 200, 'coop-wasm-modes-check-green');

    assert.deepEqual(errors, []);
    console.log(JSON.stringify({
        backend,
        adapter: await adapter(),
        c1Hero1Initial,
        c2Hero1Initial,
        c1Hero2,
        c2Hero2,
        c1SecretVisible,
        c2SecretAbsent,
        c1Hero1Moved,
        c2Hero1Moved,
        c2StartCleared,
        modesPassed,
    }));
} catch (error) {
    console.error(logs);
    throw error;
} finally {
    await browser.close();
}
