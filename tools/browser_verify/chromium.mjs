// Both test hosts use the same real Dawn/ANGLE configuration as the chosen browser mode.
export function launchOptions(backend, software) {
    const headed = backend === 'webgpu' && process.env.PATINA_HEADED_GPU === '1';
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
        const device = node.getContext('webgpu')?.getConfiguration()?.device;
        if (!device || node.__patinaObservedDevice === device) return;
        node.__patinaObservedDevice = device;
        device.addEventListener('uncapturederror', event => console.error('uncaptured GPU error:', event.error.message));
        device.lost.then(info => console.error('GPU device lost:', info.reason, info.message));
    });
}

export async function compositorInfo(browser) {
    const cdp = await browser.newBrowserCDPSession();
    try {
        const {gpu} = await cdp.send('SystemInfo.getInfo');
        return {devices: gpu.devices, features: gpu.featureStatus,
            glRenderer: gpu.auxAttributes.glRenderer, display: gpu.auxAttributes.displayType};
    } finally { await cdp.detach(); }
}
