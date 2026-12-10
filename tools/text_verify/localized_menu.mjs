// Build with cargo xtask web-build --release --example localized_menu.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';

const dir = process.argv[2];
if (!dir) throw new Error('Expected the localized_menu web bundle directory.');
const require = createRequire(resolve(process.env.PATINA_PLAYWRIGHT_ROOT || '.', 'package.json'));
const { chromium } = require('playwright');
const args = ['--disable-features=WebGPU', '--disable-webgpu', '--enable-webgl'];
if (process.env.PATINA_SOFTWARE_GL === '1') args.push('--use-angle=swiftshader', '--enable-unsafe-swiftshader');
const browser = await chromium.launch({ args });
try {
    const page = await browser.newPage({viewport: {width: 640, height: 360}});
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    const allowed = new Map([
        ['/', ['index.html', 'text/html']],
        ['/localized_menu.js', ['localized_menu.js', 'text/javascript']],
        ['/localized_menu_bg.wasm', ['localized_menu_bg.wasm', 'application/wasm']],
    ]);
    await page.route('http://localhost/**', async route => {
        const file = allowed.get(new URL(route.request().url()).pathname);
        if (!file) return route.fulfill({status: 204});
        await route.fulfill({contentType: file[1], body: await readFile(join(dir, file[0]))});
    });
    const ready = page.waitForEvent('console', {predicate: msg => msg.text().includes('ui_audio: arrows')});
    await page.goto('http://localhost/');
    await ready;
    const canvas = page.locator('canvas');
    await canvas.click({position: {x: 280, y: 120}});
    // Sample the same caption away from the animated focus ring, after a full presentation.
    const caption = async () => {
        await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
        return page.screenshot({clip: {x: 355, y: 318, width: 265, height: 13}});
    };
    const toggle = async (key, expected) => {
        const logged = page.waitForEvent('console', {predicate: msg => msg.text().includes(expected)});
        await page.keyboard.down(key);
        try { await logged; } finally { await page.keyboard.up(key); }
        return caption();
    };
    assert.ok(await canvas.evaluate(node => node.getContext('webgl2') !== null));
    const english = await caption();
    const spanish = await toggle('l', 'UI language: es');
    const pseudo = await toggle('p', 'Pseudo locale: true');
    assert.ok(!english.equals(spanish), 'switching languages changes the caption pixels');
    assert.ok(!spanish.equals(pseudo), 'pseudo mode changes the caption pixels');
    await toggle('p', 'Pseudo locale: false');
    const restored = await toggle('l', 'UI language: en');
    assert.deepEqual(restored, english, 'returning to English restores the original pixels');
    assert.deepEqual(errors, []);
    console.log(`Chromium ${browser.version()}: WebGL2 English, Spanish and pseudo captions passed`);
} finally {
    await browser.close();
}
