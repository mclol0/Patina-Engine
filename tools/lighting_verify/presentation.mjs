// Only known unpresented images get another capture. A fresh, incorrect frame reaches
// the actual lighting assertions immediately, including partially transparent failures.
export function awaitingPresentation(pixels, previous) {
    if (pixels.every(rgba => rgba.every(v => v === 0))) return 'transparent surface';
    if (previous && pixels.every((rgba, i) => rgba.every((v, c) => v === previous[i][c]))) {
        return 'previous lighting mode';
    }
    return null;
}
