//! Platform accessibility queries.
//!
//! The engine never applies these by itself: `ViewportConfig::default()` and every frame stay
//! unchanged. A game maps them to its own settings, for example:
//!
//! ```text
//! reduced = stored_setting.or_else(prefers_reduced_motion).unwrap_or(false)
//! ViewportConfig.reduced_motion = reduced
//! CameraMotionPrefs::from_reduced_motion(reduced)   // plus the game's own shake-level choice
//! ```

/// The user's OS or browser request to minimise non-essential motion:
/// `Some(true | false)` on the web (`matchMedia("(prefers-reduced-motion: reduce)").matches`),
/// `None` where it is unknown (native targets, workers, or a browser without `matchMedia`).
/// Never panics.
#[cfg(target_arch = "wasm32")]
pub fn prefers_reduced_motion() -> Option<bool> {
    use wasm_bindgen::{JsCast, JsValue};
    let window: JsValue = web_sys::window()?.into();
    let match_media = js_sys::Reflect::get(&window, &JsValue::from_str("matchMedia"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let list = match_media
        .call1(
            &window,
            &JsValue::from_str("(prefers-reduced-motion: reduce)"),
        )
        .ok()?;
    js_sys::Reflect::get(&list, &JsValue::from_str("matches"))
        .ok()?
        .as_bool()
}

/// The user's OS or browser request to minimise non-essential motion: `None` on native
/// targets (no portable query exists yet).
#[cfg(not(target_arch = "wasm32"))]
pub fn prefers_reduced_motion() -> Option<bool> {
    None
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn prefers_reduced_motion_is_none_on_native() {
        assert_eq!(prefers_reduced_motion(), None);
    }
}
