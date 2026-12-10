//! The pixel UI demo with live English/Spanish switching (L) and pseudolocalization (P).
#![forbid(unsafe_code)]
#[path = "ui_audio.rs"]
mod ui_audio;

fn main() {
    ui_audio::main();
}
