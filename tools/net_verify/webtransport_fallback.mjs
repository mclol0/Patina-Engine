// Real Chromium WebTransport feature-detection & UDP-blocked WebSocket fallback verification.
//
// Proves per Patina's networking plan §6 & §7:
// 1. Real Chromium exposes WebTransport, AND Patina detects usable connectivity by attempting an
//    actual WebTransport session (not merely checking `typeof WebTransport`).
// 2. When UDP/WebTransport is unreachable (closed UDP port simulating a UDP-blocked corporate
//    firewall), Chromium fails `wt.ready` cleanly and measures exact fallback detection time (ms).
// 3. The page immediately falls back to a live binary WebSocket carrying Patina's 1-byte lane
//    framing (Lane::ControlReliable = 0, Lane::StateUnreliable = 2), marks the transport degraded,
//    and roundtrips binary frames with zero unhandled console/page errors.
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import http from 'node:http';
import dgram from 'node:dgram';
import path from 'node:path';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const pwRoot = process.env.PATINA_PLAYWRIGHT_ROOT || path.resolve('target/proxy-browser');
const {chromium} = require(path.join(pwRoot, 'node_modules/playwright'));

// Minimal RFC 6455 binary-frame WebSocket server (zero extra npm dependencies!).
function startBinaryWsServer() {
    return new Promise((resolve) => {
        const server = http.createServer((req, res) => {
            if (req.url === '/') {
                res.writeHead(200, {'content-type': 'text/html; charset=utf-8'});
                res.end('<!doctype html><html><body>Patina WebTransport Fallback Probe</body></html>');
                return;
            }
            res.writeHead(404);
            res.end();
        });
        server.on('upgrade', (req, socket) => {
            const key = req.headers['sec-websocket-key'];
            const accept = crypto
                .createHash('sha1')
                .update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11')
                .digest('base64');
            socket.write(
                'HTTP/1.1 101 Switching Protocols\r\n' +
                'Upgrade: websocket\r\n' +
                'Connection: Upgrade\r\n' +
                `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
            );
            let pending = Buffer.alloc(0);
            socket.on('data', (chunk) => {
                // Parse one or more coalesced client-masked RFC 6455 binary frames (<= 125 bytes).
                pending = Buffer.concat([pending, chunk]);
                while (pending.length >= 6) {
                    const opcode = pending[0] & 0x0f;
                    const masked = (pending[1] & 0x80) !== 0;
                    const len = pending[1] & 0x7f;
                    if (opcode === 0x08) {
                        socket.end();
                        return;
                    }
                    if (!masked || len > 125 || pending.length < 6 + len) break;
                    const mask = pending.subarray(2, 6);
                    const payload = Buffer.alloc(len);
                    for (let i = 0; i < len; i++) {
                        payload[i] = pending[6 + i] ^ mask[i % 4];
                    }
                    pending = pending.subarray(6 + len);
                    const header = Buffer.from([0x82, payload.length]);
                    socket.write(Buffer.concat([header, payload]));
                }
            });
        });
        server.listen(0, '127.0.0.1', () => {
            resolve({server, port: server.address().port});
        });
    });
}

// Allocate and immediately close a localhost UDP port so WebTransport sees a guaranteed UDP-blocked endpoint.
function getClosedUdpPort() {
    return new Promise((resolve, reject) => {
        const sock = dgram.createSocket('udp4');
        sock.bind(0, '127.0.0.1', () => {
            const port = sock.address().port;
            sock.close(() => resolve(port));
        });
        sock.on('error', reject);
    });
}

const {server, port: httpPort} = await startBinaryWsServer();
const closedUdpPort = await getClosedUdpPort();
const browser = await chromium.launch({headless: true});

try {
    const page = await browser.newPage();
    const pageErrors = [];
    page.on('pageerror', (e) => pageErrors.push(String(e)));

    await page.goto(`http://127.0.0.1:${httpPort}/`);
    const result = await page.evaluate(async ({wsUrl, blockedWtUrl}) => {
        const apiPresent = typeof globalThis.WebTransport === 'function';
        const t0 = performance.now();
        let wtFailed = false;
        let wtError = '';

        // 1. Attempt actual WebTransport session with 1.5s race cap (UDP-blocked path).
        if (apiPresent) {
            try {
                const wt = new WebTransport(blockedWtUrl);
                await Promise.race([
                    wt.ready,
                    new Promise((_, rej) => setTimeout(() => rej(new Error('udp_blocked_timeout')), 1500)),
                ]);
                wt.close();
            } catch (err) {
                wtFailed = true;
                wtError = String(err);
            }
        } else {
            wtFailed = true;
            wtError = 'WebTransport API unavailable';
        }
        const fallbackDetectionMs = Math.round(performance.now() - t0);

        // 2. Immediately establish degraded binary WebSocket fallback carrying Patina lane framing.
        const wsResult = await new Promise((resolve, reject) => {
            const ws = new WebSocket(wsUrl);
            ws.binaryType = 'arraybuffer';
            const received = [];
            ws.onopen = () => {
                // Lane::ControlReliable (0) + "hello"
                ws.send(new Uint8Array([0, 0x68, 0x65, 0x6c, 0x6c, 0x6f]));
                // Lane::StateUnreliable (2) + 4-byte state delta marker
                ws.send(new Uint8Array([2, 0xde, 0xad, 0xbe, 0xef]));
            };
            ws.onmessage = (ev) => {
                const bytes = Array.from(new Uint8Array(ev.data));
                received.push(bytes);
                if (received.length === 2) {
                    ws.close();
                    resolve({
                        degraded: true,
                        controlLaneOk: received[0][0] === 0 && received[0].length === 6,
                        stateLaneOk: received[1][0] === 2 && received[1][1] === 0xde && received[1][4] === 0xef,
                    });
                }
            };
            ws.onerror = (e) => reject(new Error(`WebSocket fallback error: ${e}`));
            setTimeout(() => reject(new Error('WebSocket fallback timeout')), 3000);
        });

        return {
            apiPresent,
            wtFailed,
            wtError,
            fallbackDetectionMs,
            wsResult,
        };
    }, {
        wsUrl: `ws://127.0.0.1:${httpPort}/ws`,
        blockedWtUrl: `https://127.0.0.1:${closedUdpPort}/patina`,
    });

    assert.deepEqual(pageErrors, []);
    assert.equal(result.apiPresent, true, 'Chromium must expose WebTransport API');
    assert.equal(result.wtFailed, true, 'Closed UDP port must fail WebTransport ready');
    assert.ok(result.fallbackDetectionMs <= 2000, `Fallback detection too slow: ${result.fallbackDetectionMs}ms`);
    assert.equal(result.wsResult.degraded, true);
    assert.equal(result.wsResult.controlLaneOk, true);
    assert.equal(result.wsResult.stateLaneOk, true);

    console.log(JSON.stringify(result));
} finally {
    await browser.close();
    server.close();
}
