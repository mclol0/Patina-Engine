// Run the 3D rigid-body determinism gate scene in real browsers and compare it with the pin
// that native and wasm32-wasip1 tests assert (crates/engine_physics_rapier3d/tests/gate.rs).
//   node tools/physics3d_gate/browser.mjs <gate_wasm.wasm> [chromium firefox webkit]
// PATINA_PLAYWRIGHT_ROOT and PLAYWRIGHT_BROWSERS_PATH select the Playwright install.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';

const [wasmPath, ...engines] = process.argv.slice(2);
if (!wasmPath) throw Error('usage: browser.mjs <gate_wasm.wasm> [engines...]');
const gate = readFileSync(new URL('../../crates/engine_physics_rapier3d/tests/gate.rs', import.meta.url), 'utf8');
const pin = gate.match(/const GATE_PIN[\s\S]*?last: (0x[0-9a-f_]+),\s*trail: (0x[0-9a-f_]+),\s*entered: (\d+),\s*asleep: (\d+)/);
if (!pin) throw Error('GATE_PIN not found in tests/gate.rs');
const hex = s => BigInt(s.replaceAll('_', '')).toString(16).padStart(16, '0');
const expected = {last: hex(pin[1]), trail: hex(pin[2]), entered: Number(pin[3]), asleep: Number(pin[4])};
const bytes = readFileSync(wasmPath).toString('base64');
const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const playwright = require('playwright');
const results = [];
for (const name of engines.length ? engines : ['chromium', 'firefox', 'webkit']) {
    const browser = await playwright[name].launch({headless: true});
    try {
        const page = await browser.newPage();
        const got = await page.evaluate(async b64 => {
            const raw = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
            const {instance} = await WebAssembly.instantiate(raw, {});
            const e = instance.exports;
            const u64 = (hi, lo) => (BigInt(hi >>> 0) << 32n | BigInt(lo >>> 0)).toString(16).padStart(16, '0');
            const start = performance.now();
            const last = u64(e.gate_last_hi(), e.gate_last_lo());
            const ms = performance.now() - start;
            return {last, trail: u64(e.gate_trail_hi(), e.gate_trail_lo()), entered: e.gate_entered_lo() >>> 0,
                asleep: e.gate_asleep() >>> 0, ms, agent: navigator.userAgent};
        }, bytes);
        const {ms, agent, ...outcome} = got;
        assert.deepEqual(outcome, expected, `${name} differs from the native/wasip1 pin`);
        results.push({browser: name, version: browser.version(), agent, ...outcome, run_ms: Math.round(ms)});
    } finally {
        await browser.close();
    }
}
console.log(JSON.stringify({expected, results}, null, 2));
