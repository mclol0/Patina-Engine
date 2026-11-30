//! Cross-platform logging initialization (`env_logger` on desktop, `console_log` on web).

use std::sync::Once;

static LOG_INIT: Once = Once::new();

/// Initializes logging once per process (idempotent).
/// On `wasm32`, also installs `console_error_panic_hook` so panics print readable stack traces.
pub fn init_logging() {
    LOG_INIT.call_once(|| {
        #[cfg(target_arch = "wasm32")]
        {
            console_error_panic_hook::set_once();
            let _ = console_log::init_with_level(log::Level::Info);
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ =
                env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
                    .try_init();
        }
    });
}
