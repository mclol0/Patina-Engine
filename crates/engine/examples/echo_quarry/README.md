# Echo Quarry

Walk around the divider with the arrow keys. Space rings the beacon on the west side. The beacon loses its high frequencies behind the wall. Footsteps change on the wooden bridge. Enter the east cave to hear the reflected sound.

Press 1, 2 or 3 to switch between Explore, Danger and Combat. The stems share a musical clock and change gain on the next bar. R switches the weather forecast between clear and storm. The mixer generates wind and rain from the current weather.

Run `cargo run -p engine --example echo_quarry --features adaptive-audio` or `cargo xtask web-serve --example echo_quarry --release`. The first input starts the score. The original sound sources, score and LDtk surface metadata are in testdata/quarry. Regenerate the WAVs with `python3 tools/audio_verify/quarry_sounds.py`.
