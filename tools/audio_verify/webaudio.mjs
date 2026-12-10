// cargo build -p engine_audio --test browser_webaudio --target wasm32-unknown-unknown
// wasm-bindgen --target web --out-name audio --out-dir target/audio-browser target/wasm32-unknown-unknown/debug/deps/browser_webaudio-<hash>.wasm
// PATINA_PLAYWRIGHT_ROOT=<playwright install> node tools/audio_verify/webaudio.mjs target/audio-browser
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const {chromium} = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'))('playwright');
const directory = process.argv[2];
const tone = await readFile(new URL('../../crates/engine_audio/tests/fixtures/tone.ogg', import.meta.url));
const html = `<!doctype html><canvas id="engine-canvas" width="640" height="360"></canvas>
<script type="module">
import init, {start} from '/audio.js';
await init();
start();
</script>`;
const server = createServer(async (request, response) => {
    try {
        const send = (type, data) => {
            response.setHeader('Content-Type', type);
            response.end(data);
        };
        if (request.url === '/') return send('text/html', html);
        if (['/assets/first.ogg', '/assets/second.ogg'].includes(request.url)) return send('audio/ogg', tone);
        if (['/audio.js', '/audio_bg.wasm'].includes(request.url)) {
            return send(request.url.endsWith('.js') ? 'text/javascript' : 'application/wasm',
                await readFile(resolve(directory, request.url.slice(1))));
        }
        response.writeHead(404).end();
    } catch (error) {
        response.writeHead(500).end(String(error));
    }
});

await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
    browser = await chromium.launch({args: ['--no-sandbox', '--autoplay-policy=document-user-activation-required']});
    const page = await browser.newPage();
    page.on('pageerror', error => console.error(error));
    await page.addInitScript(() => {
        window.audioSmoke = {frames: 0, peakBytes: 0, acknowledged: '', action: ''};
        const smoke = window.audioSmoke;
        window.nextAudioAction = () => {
            const action = smoke.action;
            smoke.action = '';
            return action;
        };
        window.reportAudio = (action, status, bytes, cap, musicReady, firstReady, secondReady, voices) => {
            if (action) smoke.acknowledged = action;
            smoke.frames++;
            smoke.peakBytes = Math.max(smoke.peakBytes, bytes);
            smoke.state = {status, bytes, cap, musicReady, firstReady, secondReady, voices};
        };

        // Observe the actual graph in parallel with its ordinary connection to the destination.
        const connect = AudioNode.prototype.connect;
        AudioNode.prototype.connect = function (destination, ...rest) {
            const result = connect.call(this, destination, ...rest);
            if (this instanceof AudioBufferSourceNode && destination === this.context.destination) {
                if (!smoke.splitter) {
                    smoke.splitter = this.context.createChannelSplitter(2);
                    smoke.analysers = [0, 1].map(channel => {
                        const analyser = this.context.createAnalyser();
                        analyser.fftSize = 1024;
                        connect.call(smoke.splitter, analyser, channel);
                        return analyser;
                    });
                }
                connect.call(this, smoke.splitter);
            }
            return result;
        };
    });
    await page.goto('http://127.0.0.1:' + server.address().port);
    await page.waitForFunction(() => audioSmoke.state?.status === 'locked' && audioSmoke.state.musicReady, null, {timeout: 5000})
        .catch(async error => {
            throw new Error('Expected locked, indexed music before the first gesture: ' +
                JSON.stringify(await page.evaluate(() => audioSmoke.state)), {cause: error});
        });
    assert.equal(await page.evaluate(() => audioSmoke.state.bytes), 0);
    await page.locator('canvas').click({position: {x: 8, y: 8}});
    const result = await page.evaluate(async () => {
        const smoke = window.audioSmoke;
        const rms = () => (smoke.analysers || []).map(analyser => {
            const data = new Float32Array(analyser.fftSize);
            analyser.getFloatTimeDomainData(data);
            return Math.sqrt(data.reduce((sum, sample) => sum + sample * sample, 0) / data.length);
        });
        async function until(label, predicate) {
            const deadline = performance.now() + 6000;
            while (performance.now() < deadline) {
                const channels = rms();
                if (predicate(smoke.state, channels)) return {...smoke.state, rms: channels};
                await new Promise(resolve => setTimeout(resolve, 12));
            }
            throw Error(label + ' timed out ' + JSON.stringify({state: smoke.state, rms: rms()}));
        }
        async function command(action) {
            smoke.acknowledged = '';
            smoke.action = action;
            await until(action, () => smoke.acknowledged === action);
        }
        const stereoTone = (s, [l, r]) => s.status === 'stereo' && l > 0.045 && Math.abs(r - l) < 0.001;
        const music = await until('streaming music', stereoTone);
        const clock = smoke.splitter.context;
        const afterLoop = clock.currentTime + 2.4; // the fixture lasts 2.3 seconds
        const loop = await until('music after EOF', (s, lr) => clock.currentTime >= afterLoop && stereoTone(s, lr));

        await command('left');
        const left = await until('left SFX', (s, [l, r]) => s.firstReady && l > 0.045 && r < 0.0001);
        await command('right');
        const right = await until('moving right', (s, [l, r]) => l < 0.0001 && r > 0.045);
        await command('distant');
        const distant = await until('distance falloff', (s, [l, r]) => l < 0.0001 && r > 0.01 && r < right.rms[1] * 0.4);

        // Unloading the asset should retain PCM still in use by the playing voice.
        await command('unload');
        const held = await until('eviction during playback', s => !s.musicReady && !s.firstReady && s.voices === 1);
        await command('play_second');
        const attempted = smoke.frames;
        const capped = await until('budget rejection', s => smoke.frames >= attempted + 5 && !s.secondReady && s.voices === 1);
        await command('stop');
        const released = await until('voice release', (s, [l, r]) =>
            s.bytes === 0 && s.voices === 0 && l === 0 && r === 0);
        await command('play_second');
        const retried = await until('SFX retry', (s, lr) => s.secondReady && s.voices === 1 && stereoTone(s, lr));
        return {music, loop, left, right, distant, held, capped, released, retried, peakBytes: smoke.peakBytes};
    });
    for (const phase of [result.music, result.loop]) {
        assert.equal(phase.bytes, 0);
        assert.equal(phase.firstReady, false);
        assert.equal(phase.voices, 1);
    }
    const bytes = result.left.bytes;
    assert.ok(bytes >= 50_715 * 4 && bytes <= result.left.cap, JSON.stringify(result.left));
    for (const phase of [result.right, result.distant, result.held, result.capped, result.retried]) {
        assert.equal(phase.bytes, bytes);
    }
    assert.equal(result.capped.secondReady, false);
    assert.ok(result.peakBytes <= result.left.cap);
    console.log('Chromium ' + browser.version() + ' WebAudio ' + JSON.stringify(result));
} finally {
    await browser?.close();
    server.close();
}
