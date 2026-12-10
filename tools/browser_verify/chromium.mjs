// Keep the primary and fallback browser jobs on the same real browser/adapter selection.
export function chromiumArgs(backend, software) {
    if (backend === 'webgl2') {
        const args = ['--disable-features=WebGPU', '--disable-webgpu', '--enable-webgl'];
        return software ? [...args, '--use-angle=swiftshader', '--enable-unsafe-swiftshader'] : args;
    }
    if (!software) return [];
    // Select the same Vulkan software driver for Dawn's device and ANGLE's compositor.
    // Otherwise a runner with a second Vulkan ICD can render on a different device
    // from the one importing the canvas image for Chromium's screenshot.
    return [
        '--enable-unsafe-webgpu', '--enable-unsafe-swiftshader', '--use-webgpu-adapter=swiftshader',
        '--use-angle=vulkan', '--use-vulkan=swiftshader', '--enable-features=Vulkan', '--disable-vulkan-surface',
    ];
}
