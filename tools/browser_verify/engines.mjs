// Browser engines for the verification scripts. PATINA_BROWSER selects chromium (default), firefox or webkit.
import {createRequire} from 'node:module';
import {resolve} from 'node:path';

const ENGINES = ['chromium', 'firefox', 'webkit'];

export function browserName() {
    const name = process.env.PATINA_BROWSER || 'chromium';
    if (!ENGINES.includes(name)) throw Error(`PATINA_BROWSER must be one of ${ENGINES.join(', ')}, got ${name}`);
    return name;
}

export function browserType() {
    const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
    return require('playwright')[browserName()];
}

// Both test hosts use the same real Dawn/ANGLE configuration as the chosen browser mode.
export function launchOptions(backend, software) {
    const engine = browserName();
    // Headless Firefox has no GL driver on a display-less Linux host, so its WebGL2 run needs Xvfb as well.
    const headed = process.env.PATINA_HEADED_GPU === '1' && (backend === 'webgpu' || engine !== 'chromium');
    if (engine === 'firefox') {
        // The WebGL2 run hides navigator.gpu in the page, which works the same way in every engine.
        const firefoxUserPrefs = {'webgl.force-enabled': true};
        if (backend === 'webgpu') Object.assign(firefoxUserPrefs, {'dom.webgpu.enabled': true, 'gfx.webgpu.ignore-blocklist': true});
        return {headless: !headed, firefoxUserPrefs};
    }
    if (engine === 'webkit') return {headless: !headed};
    if (backend === 'webgl2') {
        const args = ['--disable-features=WebGPU', '--disable-webgpu', '--enable-webgl'];
        if (software) args.push('--use-angle=swiftshader', '--enable-unsafe-swiftshader');
        return {headless: true, args};
    }
    if (!software) return {headless: !headed, args: []};
    const args = ['--enable-unsafe-webgpu', '--enable-unsafe-swiftshader',
        '--use-webgpu-adapter=swiftshader', '--use-vulkan=swiftshader', '--enable-features=Vulkan'];
    if (headed) {
        // Full Chromium's window compositor can import the SwiftShader canvas under Xvfb.
        args.push('--use-angle=swiftshader');
    } else {
        args.push('--use-angle=vulkan', '--disable-vulkan-surface');
    }
    return {headless: !headed, args};
}

// Attach to the game's configured device without creating an adapter or a second canvas.
export async function watchDevice(canvas) {
    await canvas.evaluate(node => {
        const device = node.getContext('webgpu')?.getConfiguration?.()?.device;
        if (!device || node.__patinaObservedDevice === device) return;
        node.__patinaObservedDevice = device;
        device.addEventListener('uncapturederror', event => console.error('uncaptured GPU error:', event.error.message));
        device.lost.then(info => console.error('GPU device lost:', info.reason, info.message));
    });
}

// Chromium reports its GPU process through CDP; the other engines only name themselves.
export async function compositorInfo(browser) {
    if (browserName() !== 'chromium') return {engine: browserName(), version: browser.version()};
    const cdp = await browser.newBrowserCDPSession();
    try {
        const {gpu} = await cdp.send('SystemInfo.getInfo');
        return {devices: gpu.devices, features: gpu.featureStatus,
            glRenderer: gpu.auxAttributes.glRenderer, display: gpu.auxAttributes.displayType};
    } finally { await cdp.detach(); }
}

// The engine logs the wgpu backend it selected; return it once it appears in the captured console.
const EXPECTED = {webgpu: 'BrowserWebGpu', webgl2: 'Gl'};
export async function selectedBackend(page, logs, errors = [], timeoutMs = 30_000) {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
        for (const line of logs) {
            const m = /engine_render adapter: (.*) \((\w+), (\w+)\)/.exec(line);
            if (m) return {adapter: m[1], backend: m[2], deviceType: m[3]};
        }
        if (errors.length) throw Error(errors.join('\n'));
        if (Date.now() > deadline) return null;
        await page.waitForTimeout(50);
    }
}

export class BackendUnavailable extends Error {
    constructor(message) { super(message); this.name = 'BackendUnavailable'; }
}

// The browser never let a WebAudio context run, so no sound could reach an output device.
export class AudioOutputUnavailable extends Error {
    constructor(message) { super(message); this.name = 'AudioOutputUnavailable'; }
}

// Wait for an audio probe condition; if it never holds, report whether any context ever ran.
// Hooks record context states in window.__patinaAudioStates.
export async function waitForAudio(page, predicate, timeout = 10_000) {
    try {
        await page.waitForFunction(predicate, {}, {timeout});
    } catch (error) {
        const states = await page.evaluate(() => [...(window.__patinaAudioStates || [])]);
        if (!states.includes('running')) {
            throw new AudioOutputUnavailable(`${browserName()} never ran a WebAudio context (states seen: ${states.join(', ') || 'none'})`);
        }
        throw error;
    }
}

export function checkBackend(requested, selected) {
    if (!selected) throw Error(`engine never logged its wgpu adapter for requested ${requested}`);
    if (selected.backend === EXPECTED[requested]) return selected;
    const message = `${browserName()} requested ${requested} but wgpu selected ${selected.backend} (${selected.adapter})`;
    // A browser without a usable WebGPU adapter falls back to GL; that is a missing capability, not a broken page.
    if (requested === 'webgpu' && selected.backend === 'Gl') throw new BackendUnavailable(message);
    throw Error(message);
}
