//! Synchronous browser user-gesture hook for WebAudio unlock (`engine-seams-v1` seam `(f)`).
//!
//! Mobile browsers (especially iOS Safari and Android Chrome) require `AudioContext.resume()`
//! to run synchronously inside a trusted DOM input event handler (`pointerdown`, `touchstart`,
//! `keydown`, `mousedown`) rather than deferred to a later animation frame.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static UNLOCKED: AtomicBool = AtomicBool::new(false);
static EMIT_PENDING: AtomicBool = AtomicBool::new(false);
static GESTURE_CALLBACKS: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());

/// Event emitted once into `Events<FirstUserGestureEvent>` after the first user input gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FirstUserGestureEvent;

/// Resource querying whether the user has interacted with the window/page yet.
#[derive(Debug, Default)]
pub struct UserGestureUnlock;

impl UserGestureUnlock {
    /// Creates a `UserGestureUnlock` tracker.
    pub const fn new() -> Self {
        Self
    }

    /// Returns `true` once at least one trusted user input gesture has occurred.
    #[inline]
    pub fn is_unlocked(&self) -> bool {
        UNLOCKED.load(Ordering::Acquire)
    }

    pub(crate) fn take_newly_unlocked_event(&mut self) -> bool {
        EMIT_PENDING.swap(false, Ordering::AcqRel)
    }
}

/// Registers a callback to execute **immediately and synchronously** upon the first user gesture
/// (or immediately right now if the user has already interacted!).
///
/// `engine_audio` calls this to invoke `AudioContext.resume()` inside the browser's trusted gesture stack.
pub fn register_gesture_unlock_callback<F>(callback: F)
where
    F: FnOnce() + Send + 'static,
{
    if UNLOCKED.load(Ordering::Acquire) {
        callback();
        return;
    }
    let mut guard = GESTURE_CALLBACKS.lock().unwrap();
    if UNLOCKED.load(Ordering::Acquire) {
        drop(guard);
        callback();
    } else {
        guard.push(Box::new(callback));
    }
}

/// Triggers user-gesture unlock and runs all pending callbacks synchronously on the calling thread.
pub fn notify_user_gesture() {
    if UNLOCKED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        EMIT_PENDING.store(true, Ordering::Release);
        let callbacks: Vec<Box<dyn FnOnce() + Send>> =
            GESTURE_CALLBACKS.lock().unwrap().drain(..).collect();
        for cb in callbacks {
            cb();
        }
    }
}

/// Installs synchronous DOM capture listeners on `window` (`wasm32`) so `notify_user_gesture()`
/// runs directly inside the browser's native gesture dispatch stack.
#[cfg(target_family = "wasm")]
pub fn install_web_dom_gesture_listeners() {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let Some(window) = web_sys::window() else {
        return;
    };

    for event_name in ["pointerdown", "touchstart", "keydown", "mousedown"] {
        let handler = Closure::wrap(Box::new(move |_ev: web_sys::Event| {
            notify_user_gesture();
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window.add_event_listener_with_callback_and_bool(
            event_name,
            handler.as_ref().unchecked_ref(),
            true,
        );
        // Intentionally leaked once at startup (~4 tiny closures for lifetime of page).
        handler.forget();
    }
}
