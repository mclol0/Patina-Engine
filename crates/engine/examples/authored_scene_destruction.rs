//! The authored-scene player with 2D destruction: the same player as `authored_scene`, built
//! with the `destruction-2d` feature. Studio and MCP export use it only for scenes with
//! `engine.destructible`, so every other export keeps the player without destruction.
#[path = "authored_scene.rs"]
mod player;

fn main() {
    player::main();
}
