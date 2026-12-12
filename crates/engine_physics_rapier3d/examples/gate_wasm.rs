//! The determinism gate scene as a bare wasm module for browsers: no imports, fixed-width
//! exports only. `tools/physics3d_gate/browser.mjs` loads it in real browsers and compares the
//! digests with the pins in `tests/gate.rs`.
#![allow(unsafe_code, reason = "#[no_mangle] exports for the browser harness")]
#[path = "common/gate.rs"]
mod gate;

static mut OUTCOME: Option<gate::Outcome> = None;

fn outcome() -> gate::Outcome {
    // Single-threaded wasm: the harness calls these exports one at a time.
    #[allow(static_mut_refs)]
    unsafe {
        *OUTCOME.get_or_insert_with(gate::run)
    }
}

fn hi(v: u64) -> u32 {
    u32::try_from(v >> 32).unwrap_or(0)
}
fn lo(v: u64) -> u32 {
    u32::try_from(v & 0xffff_ffff).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn gate_last_hi() -> u32 {
    hi(outcome().last)
}
#[unsafe(no_mangle)]
pub extern "C" fn gate_last_lo() -> u32 {
    lo(outcome().last)
}
#[unsafe(no_mangle)]
pub extern "C" fn gate_trail_hi() -> u32 {
    hi(outcome().trail)
}
#[unsafe(no_mangle)]
pub extern "C" fn gate_trail_lo() -> u32 {
    lo(outcome().trail)
}
#[unsafe(no_mangle)]
pub extern "C" fn gate_entered_lo() -> u32 {
    lo(outcome().entered)
}
#[unsafe(no_mangle)]
pub extern "C" fn gate_asleep() -> u32 {
    outcome().asleep
}
