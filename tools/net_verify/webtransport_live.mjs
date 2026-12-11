// Real-browser check of Patina's WebTransport path: the browser runs the Rust `WebTransportAdapter`
// (compiled to wasm) against the Rust server on the shared QUIC endpoint (`webtransport_echo`).
//
// Proves, per browser:
// 1. A session opens with a pinned 7-day ECDSA development certificate (serverCertificateHashes).
// 2. Both unreliable lanes round-trip as datagrams and both reliable lanes round-trip as streams,
//    including a 48 KiB reliable message, byte for byte.
// 3. An oversized datagram is refused by the adapter instead of being truncated.
// 4. A server-side disconnect and a page-side close both reach the other side.
// 5. A page from an origin the server does not allow cannot open a session.
//
// usage: node tools/net_verify/webtransport_live.mjs <webtransport_echo binary> <wasm-bindgen dir> [chromium|firefox ...]
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {readFile} from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import readline from 'node:readline';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const pwRoot = process.env.PATINA_PLAYWRIGHT_ROOT || path.resolve('target/proxy-browser');
const playwright = require(path.join(pwRoot, 'node_modules/playwright'));

const [echoBinary, probeDir, ...requested] = process.argv.slice(2);
assert.ok(echoBinary && probeDir, 'usage: webtransport_live.mjs <echo binary> <probe dir> [browsers]');
const browsers = requested.length ? requested : ['chromium', 'firefox'];

// Pages come from real loopback HTTP servers, not Playwright request interception: in Firefox,
// interception also captures the WebTransport CONNECT channel and aborts it.
async function startPageServer(probe) {
    const server = http.createServer(async (req, res) => {
        const name = new URL(req.url, 'http://127.0.0.1').pathname;
        if (name === '/') {
            res.writeHead(200, {'content-type': 'text/html; charset=utf-8'});
            return res.end('<!doctype html><title>patina webtransport</title>');
        }
        if (name === '/webtransport_probe.js' || name === '/webtransport_probe_bg.wasm') {
            res.writeHead(200, {'content-type': name.endsWith('.js') ? 'text/javascript' : 'application/wasm'});
            return res.end(await readFile(path.join(probe, name.slice(1))));
        }
        res.writeHead(404);
        res.end();
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    return {server, origin: `http://127.0.0.1:${server.address().port}`};
}

const allowedPages = await startPageServer(probeDir);
const refusedPages = await startPageServer(probeDir);
const ALLOWED = allowedPages.origin;
const REFUSED = refusedPages.origin;

function startServer() {
    const child = spawn(echoBinary, [ALLOWED], {stdio: ['pipe', 'pipe', 'inherit']});
    const lines = [];
    let onReady;
    const ready = new Promise((resolve, reject) => {
        onReady = resolve;
        child.once('exit', code => reject(Error(`echo server exited early with ${code}`)));
    });
    readline.createInterface({input: child.stdout}).on('line', line => {
        const event = JSON.parse(line);
        lines.push(event);
        if (event.event === 'ready') onReady(event);
    });
    return {child, lines, ready};
}

async function waitFor(predicate, label, ms = 10_000) {
    const deadline = Date.now() + ms;
    while (Date.now() < deadline) {
        if (predicate()) return;
        await new Promise(r => setTimeout(r, 20));
    }
    throw Error('timed out waiting for ' + label);
}

async function openPage(browser, origin) {
    const context = await browser.newContext();
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await page.goto(origin + '/');
    return {context, page, errors};
}

// Runs in the page: drive the wasm adapter through a full session.
async function sessionInPage({port, pin}) {
    const wasm = await import('/webtransport_probe.js');
    await wasm.default();
    const sleep = ms => new Promise(r => setTimeout(r, ms));
    const events = [];
    const pump = probe => { for (const e of probe.poll()) events.push(e); };
    const waitFor = async (predicate, label) => {
        for (let i = 0; i < 500; i++) {
            if (predicate()) return;
            await sleep(20);
        }
        throw Error('page timed out waiting for ' + label + ': ' + JSON.stringify(events.map(e => e.kind + ':' + (e.detail ?? e.lane))));
    };
    const url = `https://127.0.0.1:${port}/patina`;
    const out = {};

    const probe = new wasm.WtProbe(url, pin);
    const pumping = setInterval(() => pump(probe), 5);
    try {
        await waitFor(() => events.some(e => e.kind === 'connected'), 'connected');
        const big = new Uint8Array(48 * 1024).map((_, i) => (i * 31 + 7) & 0xff);
        const sent = {
            0: new TextEncoder().encode('control-hello'),
            1: big,
            2: new TextEncoder().encode('state-datagram'),
            3: new TextEncoder().encode('input-datagram'),
        };
        for (const lane of [0, 1]) probe.send(lane, sent[lane]);
        // Datagrams may be dropped by design, so resend until each lane has echoed once.
        for (let attempt = 0; attempt < 20; attempt++) {
            for (const lane of [2, 3]) {
                if (!events.some(e => e.kind === 'message' && e.lane === lane)) probe.send(lane, sent[lane]);
            }
            await sleep(50);
            if ([0, 1, 2, 3].every(l => events.some(e => e.kind === 'message' && e.lane === l))) break;
        }
        await waitFor(() => [0, 1, 2, 3].every(l => events.some(e => e.kind === 'message' && e.lane === l)), 'all four lanes');
        out.echoes = {};
        for (const lane of [0, 1, 2, 3]) {
            const echo = events.find(e => e.kind === 'message' && e.lane === lane);
            out.echoes[lane] = {
                bytes: echo.payload.length,
                identical: echo.payload.length === sent[lane].length && echo.payload.every((b, i) => b === sent[lane][i]),
            };
        }
        try {
            probe.send(2, new Uint8Array(1201));
            out.oversizedDatagram = 'accepted';
        } catch (e) {
            out.oversizedDatagram = String(e);
        }
        out.stats = JSON.parse(probe.stats());
        probe.send(1, new TextEncoder().encode('close'));
        await waitFor(() => events.some(e => e.kind === 'disconnected'), 'server-side disconnect');
        out.serverDisconnect = events.find(e => e.kind === 'disconnected').detail;
        try {
            probe.send(0, new Uint8Array([1]));
            out.sendAfterClose = 'accepted';
        } catch (e) {
            out.sendAfterClose = String(e);
        }
    } finally {
        clearInterval(pumping);
    }

    // A second session, closed by the page.
    events.length = 0;
    const second = new wasm.WtProbe(url, pin);
    const pumpingSecond = setInterval(() => pump(second), 5);
    try {
        await waitFor(() => events.some(e => e.kind === 'connected'), 'second session connected');
        second.disconnect();
        pump(second);
        out.pageClose = events.filter(e => e.kind === 'disconnected').length;
    } finally {
        clearInterval(pumpingSecond);
    }
    return out;
}

async function refusedInPage({port, pin}) {
    const wasm = await import('/webtransport_probe.js');
    await wasm.default();
    const probe = new wasm.WtProbe(`https://127.0.0.1:${port}/patina`, pin);
    for (let i = 0; i < 500; i++) {
        const events = probe.poll();
        if (events.length) return events.map(e => ({kind: e.kind, detail: e.detail}));
        await new Promise(r => setTimeout(r, 20));
    }
    return [];
}

const server = startServer();
const results = {};
try {
    const {port, cert_sha256: pin, not_after_unix: notAfter} = await server.ready;
    results.server = {port, notAfterDays: (notAfter - Date.now() / 1000) / 86400};
    for (const name of browsers) {
        const launchOptions = name === 'firefox' ? {firefoxUserPrefs: {
            'network.http.http3.enable': true,
            'network.webtransport.enabled': true,
            'network.webtransport.datagrams.enabled': true,
        }} : {};
        const browser = await playwright[name].launch({headless: true, ...launchOptions});
        const result = {version: browser.version()};
        results[name] = result;
        try {
            const before = server.lines.length;
            const allowed = await openPage(browser, ALLOWED);
            Object.assign(result, await allowed.page.evaluate(sessionInPage, {port, pin}));
            await waitFor(() => server.lines.slice(before).filter(e => e.event === 'disconnected').length >= 2, 'server saw both sessions end');
            const seen = server.lines.slice(before);
            result.server = {
                connected: seen.filter(e => e.event === 'connected').map(e => e.remote),
                messageLanes: [...new Set(seen.filter(e => e.event === 'message').map(e => e.lane))].sort(),
                bigMessageBytes: seen.find(e => e.event === 'message' && e.lane === 1 && e.len > 1000)?.len,
                disconnected: seen.filter(e => e.event === 'disconnected').map(e => e.reason),
            };
            result.pageErrors = allowed.errors;
            await allowed.context.close();

            const beforeRefusal = server.lines.length;
            const refused = await openPage(browser, REFUSED);
            result.refusedOrigin = await refused.page.evaluate(refusedInPage, {port, pin});
            result.refusedOriginServerConnects = server.lines.slice(beforeRefusal).filter(e => e.event === 'connected').length;
            await refused.context.close();

            for (const lane of ['0', '1', '2', '3']) {
                assert.ok(result.echoes[lane].identical, `${name}: lane ${lane} echo differs`);
            }
            assert.equal(result.echoes['1'].bytes, 48 * 1024);
            assert.equal(result.server.bigMessageBytes, 48 * 1024);
            assert.deepEqual(result.server.messageLanes, [0, 1, 2, 3]);
            assert.match(result.oversizedDatagram, /too large|PayloadTooLarge|exceeds/i);
            assert.match(result.sendAfterClose, /disconnect/i);
            assert.match(result.serverDisconnect, /closed by the echo server/);
            assert.equal(result.pageClose, 1);
            assert.ok(result.server.connected.every(r => r.includes('webtransport /patina origin ' + ALLOWED)));
            assert.equal(result.server.disconnected.length, 2);
            assert.deepEqual(result.pageErrors, []);
            assert.equal(result.refusedOrigin.length, 1);
            assert.equal(result.refusedOrigin[0].kind, 'disconnected');
            assert.equal(result.refusedOriginServerConnects, 0);
            result.pass = true;
        } catch (error) {
            result.pass = false;
            result.error = String(error?.stack || error);
        } finally {
            await browser.close();
        }
    }
} finally {
    server.child.stdin.end();
    server.child.kill();
    allowedPages.server.close();
    refusedPages.server.close();
}
console.log(JSON.stringify(results, null, 2));
process.exit(browsers.every(name => results[name]?.pass) ? 0 : 1);
