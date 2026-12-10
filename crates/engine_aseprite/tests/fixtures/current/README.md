# Current hue and saturation references

Aseprite 1.3.18.6 exported these three PNGs from the matching MIT-licensed files in `testdata/aseprite`. That corpus also retains the original PNGs for older Aseprite versions. The current editor handles equal RGB channels differently in hue and saturation blending. The composition tests compare exact visible RGBA values to the current exports.

Reproduce each PNG from the repository root with `aseprite -b testdata/aseprite/blend_hue.aseprite --save-as crates/engine_aseprite/tests/fixtures/current/blend_hue.png`, substituting `blend_saturation` or `blend_saturation_bug` for the other two. [Source assets and licence](../../../../../testdata/aseprite/README.md)

The original one-pixel `indexed-opacity.ase` draws a 50%-opacity multiply layer over an indexed background. Aseprite 1.3.18.6 exported `indexed-opacity-rgba.png` with `--color-mode rgb --save-as`, preserving the resulting colour in the RGBA destination.
