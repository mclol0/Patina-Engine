// Run the ignored destruction timing tests (built for wasm32-wasip1) in a real browser, CPU only.
// No GPU path is involved: the page never touches navigator.gpu or WebGL, so these numbers are
// CPU timings in the browser's Wasm engine, not WebGPU or WebGL2 evidence.
//
//   node tools/destruction_verify/measure.mjs [--repeat N] <test.wasm>...
//
// PATINA_BROWSER=firefox or webkit runs the same binaries in that engine (Chromium is the
// default). Each reports its own timer step; WebKit steps in 1 ms even cross-origin isolated.
//
// Each binary runs with `--include-ignored --nocapture --test-threads=1`, so its pinned digest
// tests run too and every timed run asserts its scene's pin. The page is served cross-origin
// isolated (COOP/COEP) so performance.now() has the browser's finest resolution; that
// resolution is reported with the numbers. A tiny WASI shim covers exactly the imports the
// test binaries use: arguments, clocks, stdout/stderr, random bytes and no files.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {basename} from 'node:path';
import {browserName, browserType} from '../browser_verify/engines.mjs';

const args = process.argv.slice(2);
let repeat = 3;
if (args[0] === '--repeat') {
    repeat = Number(args[1]);
    args.splice(0, 2);
}
assert.ok(Number.isInteger(repeat) && repeat > 0, '--repeat takes a positive whole number');
assert.ok(args.length > 0, 'give one or more wasm32-wasip1 test binaries');

const origin = 'http://127.0.0.1:7316';
const isolated = {'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': 'require-corp'};

// Runs in the page: instantiate one wasip1 test binary and return what it printed.
async function runWasi(url, argv) {
    const bytes = await (await fetch(url)).arrayBuffer();
    let memory;
    const out = [];
    const view = () => new DataView(memory.buffer);
    const enc = new TextEncoder(), dec = new TextDecoder();
    const strings = argv.map(a => enc.encode(a + '\0'));
    class Exit { constructor(code) { this.code = code; } }
    const EBADF = 8, ENOENT = 44, ESPIPE = 70;
    const wasi = {
        args_sizes_get(argc, size) {
            view().setUint32(argc, strings.length, true);
            view().setUint32(size, strings.reduce((n, s) => n + s.length, 0), true);
            return 0;
        },
        args_get(ptrs, buf) {
            for (const s of strings) {
                view().setUint32(ptrs, buf, true);
                new Uint8Array(memory.buffer, buf, s.length).set(s);
                ptrs += 4;
                buf += s.length;
            }
            return 0;
        },
        environ_sizes_get(count, size) {
            view().setUint32(count, 0, true);
            view().setUint32(size, 0, true);
            return 0;
        },
        environ_get() { return 0; },
        clock_time_get(id, _precision, at) {
            // 0 is the realtime clock; everything else is monotonic, which Instant uses.
            const ns = id === 0 ? BigInt(Date.now()) * 1_000_000n : BigInt(Math.round(performance.now() * 1e6));
            view().setBigUint64(at, ns, true);
            return 0;
        },
        fd_write(fd, iovs, count, written) {
            if (fd !== 1 && fd !== 2) return EBADF;
            let n = 0;
            for (let i = 0; i < count; i++) {
                const ptr = view().getUint32(iovs + i * 8, true), len = view().getUint32(iovs + i * 8 + 4, true);
                out.push(dec.decode(new Uint8Array(memory.buffer, ptr, len)));
                n += len;
            }
            view().setUint32(written, n, true);
            return 0;
        },
        fd_read(fd, _iovs, _count, read) {
            if (fd !== 0) return EBADF;
            view().setUint32(read, 0, true);
            return 0;
        },
        fd_fdstat_get(fd, at) {
            if (fd > 2) return EBADF;
            new Uint8Array(memory.buffer, at, 24).fill(0);
            view().setUint8(at, 2); // character device
            return 0;
        },
        fd_prestat_get() { return EBADF; }, // no preopened directories
        fd_prestat_dir_name() { return EBADF; },
        fd_close() { return EBADF; },
        fd_seek() { return ESPIPE; },
        fd_filestat_get() { return EBADF; },
        path_open() { return ENOENT; },
        path_filestat_get() { return ENOENT; },
        path_readlink() { return ENOENT; },
        random_get(buf, len) {
            for (let i = 0; i < len; i += 65536) {
                crypto.getRandomValues(new Uint8Array(memory.buffer, buf + i, Math.min(65536, len - i)));
            }
            return 0;
        },
        sched_yield() { return 0; },
        proc_exit(code) { throw new Exit(code); },
    };
    const {instance} = await WebAssembly.instantiate(bytes, {wasi_snapshot_preview1: wasi});
    memory = instance.exports.memory;
    let code = 0;
    try {
        instance.exports._start();
    } catch (e) {
        if (!(e instanceof Exit)) return {code: -1, out: out.join('') + '\n' + String(e && e.stack || e)};
        code = e.code;
    }
    // The smallest step performance.now() takes here, milliseconds.
    let step = Infinity;
    for (let i = 0, last = performance.now(); i < 200000 && step > 0.0005; i++) {
        const t = performance.now();
        if (t > last) step = Math.min(step, t - last);
        last = t;
    }
    return {code, out: out.join(''), step, isolated: self.crossOriginIsolated};
}

const browser = await browserType().launch({headless: true});
try {
    const version = browser.version();
    const page = await browser.newPage();
    const files = new Map(args.map((path, i) => [`/${i}.wasm`, path]));
    await page.route(origin + '/**', async route => {
        const path = new URL(route.request().url()).pathname;
        if (path === '/') return route.fulfill({contentType: 'text/html', headers: isolated, body: '<!doctype html><title>measure</title>'});
        if (!files.has(path)) return route.fulfill({status: 404});
        return route.fulfill({contentType: 'application/wasm', headers: isolated, body: await readFile(files.get(path))});
    });
    await page.goto(origin + '/');
    const ua = await page.evaluate(() => navigator.userAgent);
    const cores = await page.evaluate(() => navigator.hardwareConcurrency);
    console.log(`BROWSER ${browserName()} ${version} (headless), CPU only: no GPU path involved; ${cores} logical cores; ${ua}`);
    for (const [url, path] of files) {
        for (let run = 1; run <= repeat; run++) {
            await page.reload();
            const r = await page.evaluate(([u, a]) => (0, eval)(`(${a.f})`)(u, a.argv),
                [url, {f: runWasi.toString(), argv: [basename(path), '--include-ignored', '--nocapture', '--test-threads=1']}]);
            assert.equal(r.isolated, true, 'the page must be cross-origin isolated for fine timers');
            assert.equal(r.code, 0, `${basename(path)} run ${run} failed:\n${r.out}`);
            const result = r.out.split('\n').find(l => l.startsWith('test result:'));
            assert.ok(result && result.startsWith('test result: ok.'), `${basename(path)} run ${run}:\n${r.out}`);
            console.log(`RUN ${basename(path)} ${run}/${repeat}: ${result.trim()}; performance.now() step ${r.step.toFixed(4)} ms`);
            for (const line of r.out.split('\n')) {
                const at = line.indexOf('MEASURE ');
                if (at >= 0) console.log(line.slice(at));
            }
        }
    }
} finally {
    await browser.close();
}
