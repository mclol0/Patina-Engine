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
//!
//! # Platform sources
//!
//! - **Web (`wasm32`):** `window.matchMedia("(prefers-reduced-motion: reduce)").matches`.
//! - **Windows:** `Windows::UI::ViewManagement::UISettings::AnimationsEnabled()` (inverted;
//!   `None` on WinRT error). Creating `UISettings` initialises COM's implicit MTA on the process
//!   if COM is not yet initialised, which is harmless before `winit` creates its STA window.
//! - **macOS:** `NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()`.
//! - **Linux:** combines optional XDG Desktop Portal D-Bus settings (when the off-by-default
//!   `linux-portal` feature is enabled: `org.freedesktop.portal.Settings.ReadOne` with `Read`
//!   fallback for older v1 portals, reading `("org.freedesktop.appearance", "reduced-motion")`
//!   and `("org.gnome.desktop.interface", "enable-animations")` on a helper thread bounded by a
//!   `250 ms` channel timeout plus a `200 ms` `zbus` method timeout) with `$XDG_CONFIG_HOME`
//!   (default `$HOME/.config`) `gtk-4.0/settings.ini` before `gtk-3.0/settings.ini`
//!   (`[Settings] gtk-enable-animations`, parsed per GLib `GKeyFile`: `#` comments and
//!   case-sensitive `true`/`false`/`1`/`0`). Returns `Some(true)` if any source requests reduced
//!   motion, `Some(false)` only when at least one source positively reports animations enabled
//!   (`enable-animations == true` or `gtk-enable-animations` `true`/`1`) and none requests
//!   reduced motion — portal `reduced-motion == 0` (or an unknown value) means "no preference"
//!   and yields `None` when alone — and `None` otherwise.
//! - **Other targets (`android`, `ios`, etc.):** `None`.
//!
//! On native targets the result is cached in a [`std::sync::OnceLock`] on first call so subsequent
//! queries are instantaneous and deterministic within a process.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

/// The user's OS or browser request to minimise non-essential motion:
/// `Some(true)` when reduced motion is requested, `Some(false)` when full motion / animations are
/// positively enabled, and `None` where the preference is unknown (unsupported targets, workers,
/// headless environments without desktop settings, or `org.freedesktop.appearance`
/// `reduced-motion == 0` with no positive animations-enabled signal).
///
/// Never panics; on native targets the result is cached after the first call.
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

/// The user's OS request to minimise non-essential motion:
/// `Some(true)` when reduced motion is requested, `Some(false)` when animations are positively
/// reported as enabled (`enable-animations == true` on Linux portal or `true`/`1` in GTK
/// `settings.ini`; portal `reduced-motion == 0` alone means "no preference" and returns `None`),
/// and `None` where unknown. Cached after the first call; never panics.
#[cfg(not(target_arch = "wasm32"))]
pub fn prefers_reduced_motion() -> Option<bool> {
    static CACHED: OnceLock<Option<bool>> = OnceLock::new();
    cached_reduced_motion(&CACHED, query_native_reduced_motion)
}

#[cfg(not(target_arch = "wasm32"))]
fn cached_reduced_motion(
    cell: &OnceLock<Option<bool>>,
    query: impl FnOnce() -> Option<bool>,
) -> Option<bool> {
    *cell.get_or_init(query)
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
fn query_native_reduced_motion() -> Option<bool> {
    // Note: `UISettings::new()` activates a WinRT RoActivateInstance class and initialises COM's
    // implicit MTA (`CoIncrementMTAUsage`) on the process if COM is not yet initialised. That does
    // not change any calling thread's apartment model and is harmless before `winit` sets up STA.
    use windows::UI::ViewManagement::UISettings;
    UISettings::new()
        .and_then(|settings| settings.AnimationsEnabled())
        .ok()
        .map(|enabled| !enabled)
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "macos"))]
fn query_native_reduced_motion() -> Option<bool> {
    use objc2_app_kit::NSWorkspace;
    Some(NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion())
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
const PORTAL_THREAD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
const PORTAL_METHOD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);

#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
fn query_native_reduced_motion() -> Option<bool> {
    let config_dir = xdg_config_dir_from(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    );
    query_linux(
        None,
        config_dir.as_deref(),
        PORTAL_THREAD_TIMEOUT,
        PORTAL_METHOD_TIMEOUT,
    )
}

/// Unified Linux reduced-motion query combining XDG Desktop Portal votes (`bus_address`: `None`
/// for the process session bus, `Some(addr)` for an explicit D-Bus address) with GTK
/// `settings.ini` under `config_dir`.
#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
fn query_linux(
    bus_address: Option<&str>,
    config_dir: Option<&std::path::Path>,
    thread_timeout: std::time::Duration,
    method_timeout: std::time::Duration,
) -> Option<bool> {
    let portal_votes = query_linux_portal(bus_address, thread_timeout, method_timeout);
    if portal_votes.contains(&MotionVote::Reduce) {
        return Some(true);
    }
    let gtk_vote = config_dir.map_or(MotionVote::NoPreference, |dir| {
        read_gtk_reduced_motion_from_config_dir(dir)
    });
    combine_motion_votes([portal_votes[0], portal_votes[1], gtk_vote])
}

#[cfg(all(
    not(target_arch = "wasm32"),
    not(target_os = "windows"),
    not(target_os = "macos"),
    not(target_os = "linux"),
))]
fn query_native_reduced_motion() -> Option<bool> {
    None
}

/// Single-source observation feeding [`combine_motion_votes`].
#[cfg(any(target_os = "linux", all(test, not(target_arch = "wasm32"))))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionVote {
    /// Source was absent, errored, timed out, or reported "no preference"
    /// (`org.freedesktop.appearance` `reduced-motion == 0` or unknown).
    NoPreference,
    /// Source positively reported full animations enabled (`enable-animations == true`
    /// or `gtk-enable-animations` `true`/`1`).
    Full,
    /// Source positively requested reduced motion (`reduced-motion == 1`,
    /// `enable-animations == false`, or `gtk-enable-animations` `false`/`0`).
    Reduce,
}

/// Combines observations across Linux desktop sources:
/// - `Some(true)` if any source reported [`MotionVote::Reduce`];
/// - `Some(false)` only when at least one source positively reported [`MotionVote::Full`] and
///   none reported [`MotionVote::Reduce`];
/// - `None` otherwise (`reduced-motion == 0` alone is `None`, never `Some(false)`).
#[cfg(any(target_os = "linux", all(test, not(target_arch = "wasm32"))))]
fn combine_motion_votes(votes: impl IntoIterator<Item = MotionVote>) -> Option<bool> {
    let mut saw_full = false;
    for vote in votes {
        match vote {
            MotionVote::Reduce => return Some(true),
            MotionVote::Full => saw_full = true,
            MotionVote::NoPreference => {}
        }
    }
    if saw_full { Some(false) } else { None }
}

/// Maps `org.freedesktop.appearance` `reduced-motion` (`u32`) to a [`MotionVote`]:
/// `1` = reduce; `0` = no preference (not `Full`); unknown values = `NoPreference`.
#[cfg(any(
    all(target_os = "linux", feature = "linux-portal"),
    all(test, not(target_arch = "wasm32"))
))]
fn decode_portal_appearance_u32(value: Option<u32>) -> MotionVote {
    match value {
        Some(1) => MotionVote::Reduce,
        _ => MotionVote::NoPreference,
    }
}

/// Maps `org.gnome.desktop.interface` `enable-animations` (`bool`) to a [`MotionVote`]:
/// `false` = reduce; `true` = animations enabled (`Full`); missing/error = `NoPreference`.
#[cfg(any(
    all(target_os = "linux", feature = "linux-portal"),
    all(test, not(target_arch = "wasm32"))
))]
fn decode_portal_gnome_bool(value: Option<bool>) -> MotionVote {
    match value {
        Some(false) => MotionVote::Reduce,
        Some(true) => MotionVote::Full,
        None => MotionVote::NoPreference,
    }
}

/// Resolves the XDG base config directory from `XDG_CONFIG_HOME` (if non-empty and absolute)
/// else `$HOME/.config`.
#[cfg(any(target_os = "linux", all(test, not(target_arch = "wasm32"))))]
fn xdg_config_dir_from(
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};
    if let Some(xdg) = xdg_config_home
        && !xdg.is_empty()
    {
        let path = Path::new(xdg);
        if path.is_absolute() {
            return Some(path.to_path_buf());
        }
    }
    let home = home.filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(".config"))
}

/// Reads `gtk-4.0/settings.ini` before `gtk-3.0/settings.ini` under `config_dir`.
/// Falls through to `gtk-3.0/settings.ini` if `gtk-4.0/settings.ini` is missing, unreadable,
/// or contains no valid `[Settings] gtk-enable-animations` entry.
#[cfg(any(target_os = "linux", all(test, not(target_arch = "wasm32"))))]
fn read_gtk_reduced_motion_from_config_dir(config_dir: &std::path::Path) -> MotionVote {
    for rel in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        if let Ok(contents) = std::fs::read_to_string(config_dir.join(rel)) {
            let vote = parse_gtk_settings_ini(&contents);
            if vote != MotionVote::NoPreference {
                return vote;
            }
        }
    }
    MotionVote::NoPreference
}

/// Parses `[Settings] gtk-enable-animations` from a GTK `settings.ini` file following GLib
/// `GKeyFile` rules: `#` comments only (`;` is not a comment in `GKeyFile`) and case-sensitive
/// boolean literals `true`/`false`/`1`/`0`.
#[cfg(any(target_os = "linux", all(test, not(target_arch = "wasm32"))))]
fn parse_gtk_settings_ini(contents: &str) -> MotionVote {
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let mut in_settings = false;
    let mut result = MotionVote::NoPreference;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(section) = rest.strip_suffix(']') {
                in_settings = section.trim() == "Settings";
            } else {
                in_settings = false;
            }
            continue;
        }
        if !in_settings {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "gtk-enable-animations" {
            continue;
        }
        let val = value.trim();
        if val == "0" || val == "false" {
            result = MotionVote::Reduce;
        } else if val == "1" || val == "true" {
            result = MotionVote::Full;
        }
    }
    result
}

/// Runs `work` on a dedicated helper thread and waits up to `timeout` on a bounded channel.
/// Returns `None` if thread creation fails, `work` panics, or `timeout` elapses.
#[cfg(any(
    all(target_os = "linux", feature = "linux-portal"),
    all(test, not(target_arch = "wasm32"))
))]
fn run_with_timeout<T: Send + 'static>(
    timeout: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("engine-a11y-portal".into())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .ok()?;
    rx.recv_timeout(timeout).ok()
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    not(feature = "linux-portal")
))]
fn query_linux_portal(
    _bus_address: Option<&str>,
    _thread_timeout: std::time::Duration,
    _method_timeout: std::time::Duration,
) -> [MotionVote; 2] {
    [MotionVote::NoPreference, MotionVote::NoPreference]
}

/// Queries the XDG Settings portal on a dedicated helper thread.
///
/// Note: workspace `Cargo.toml` configures `zbus` with `default-features = false,
/// features = ["async-io"]`. Enabling `zbus`'s `tokio` feature anywhere in the dependency graph
/// would make `zbus` expect an entered Tokio runtime on this thread instead of `async-io`,
/// breaking `futures_lite::future::block_on`.
#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
fn query_linux_portal(
    bus_address: Option<&str>,
    thread_timeout: std::time::Duration,
    method_timeout: std::time::Duration,
) -> [MotionVote; 2] {
    let addr = bus_address.map(str::to_owned);
    run_with_timeout(thread_timeout, move || {
        futures_lite::future::block_on(async move {
            let builder_res = match addr.as_deref() {
                Some(a) => zbus::connection::Builder::address(a),
                None => zbus::connection::Builder::session(),
            };
            let Ok(builder) = builder_res else {
                return [MotionVote::NoPreference, MotionVote::NoPreference];
            };
            query_portal_with_builder(builder, method_timeout).await
        })
    })
    .unwrap_or([MotionVote::NoPreference, MotionVote::NoPreference])
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
fn unwrap_portal_value<'a>(
    mut value: &'a zbus::zvariant::Value<'a>,
) -> &'a zbus::zvariant::Value<'a> {
    while let zbus::zvariant::Value::Value(inner) = value {
        value = inner;
    }
    value
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
fn decode_portal_appearance_owned(owned: &zbus::zvariant::OwnedValue) -> MotionVote {
    let raw = match unwrap_portal_value(owned) {
        zbus::zvariant::Value::U32(n) => Some(*n),
        _ => None,
    };
    decode_portal_appearance_u32(raw)
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
fn decode_portal_gnome_owned(owned: &zbus::zvariant::OwnedValue) -> MotionVote {
    let raw = match unwrap_portal_value(owned) {
        zbus::zvariant::Value::Bool(b) => Some(*b),
        _ => None,
    };
    decode_portal_gnome_bool(raw)
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
async fn portal_call_setting_method(
    conn: &zbus::Connection,
    method: &str,
    namespace: &str,
    key: &str,
) -> zbus::Result<zbus::zvariant::OwnedValue> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            method,
            &(namespace, key),
        )
        .await?;
    reply.body().deserialize::<zbus::zvariant::OwnedValue>()
}

/// Reads `(namespace, key)` via `org.freedesktop.portal.Settings.ReadOne`, falling back to v1
/// `Read` when `ReadOne` returns a D-Bus `MethodError` other than
/// `org.freedesktop.portal.Error.NotFound` (for example `UnknownMethod` on older portals).
#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
async fn portal_read_one(
    conn: &zbus::Connection,
    namespace: &str,
    key: &str,
) -> Option<zbus::zvariant::OwnedValue> {
    match portal_call_setting_method(conn, "ReadOne", namespace, key).await {
        Ok(val) => Some(val),
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() != "org.freedesktop.portal.Error.NotFound" =>
        {
            portal_call_setting_method(conn, "Read", namespace, key)
                .await
                .ok()
        }
        Err(_) => None,
    }
}

#[cfg(all(
    not(target_arch = "wasm32"),
    target_os = "linux",
    feature = "linux-portal"
))]
async fn query_portal_with_builder(
    builder: zbus::connection::Builder<'_>,
    method_timeout: std::time::Duration,
) -> [MotionVote; 2] {
    let Ok(conn) = builder.method_timeout(method_timeout).build().await else {
        return [MotionVote::NoPreference, MotionVote::NoPreference];
    };
    let appearance = portal_read_one(&conn, "org.freedesktop.appearance", "reduced-motion")
        .await
        .map_or(MotionVote::NoPreference, |v| {
            decode_portal_appearance_owned(&v)
        });
    if appearance == MotionVote::Reduce {
        return [MotionVote::Reduce, MotionVote::NoPreference];
    }
    let gnome = portal_read_one(&conn, "org.gnome.desktop.interface", "enable-animations")
        .await
        .map_or(MotionVote::NoPreference, |v| decode_portal_gnome_owned(&v));
    [appearance, gnome]
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "engine-platform-a11y-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn prefers_reduced_motion_returns_within_one_second_and_stays_consistent() {
        let start = Instant::now();
        let first = prefers_reduced_motion();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "prefers_reduced_motion took {elapsed:?} (>= 1 s)"
        );
        let second = prefers_reduced_motion();
        assert_eq!(first, second);
    }

    #[test]
    fn cached_reduced_motion_runs_query_once() {
        for initial in [Some(true), Some(false), None] {
            let cell = OnceLock::new();
            let calls = AtomicUsize::new(0);
            let a = cached_reduced_motion(&cell, || {
                calls.fetch_add(1, Ordering::SeqCst);
                initial
            });
            let b = cached_reduced_motion(&cell, || {
                calls.fetch_add(1, Ordering::SeqCst);
                Some(!initial.unwrap_or(false))
            });
            assert_eq!(a, initial);
            assert_eq!(b, initial);
            assert_eq!(calls.load(Ordering::SeqCst), 1, "query must run only once");
        }
    }

    #[test]
    fn portal_scalar_mappers_treat_appearance_zero_as_no_preference() {
        assert_eq!(
            decode_portal_appearance_u32(Some(0)),
            MotionVote::NoPreference
        );
        assert_eq!(decode_portal_appearance_u32(Some(1)), MotionVote::Reduce);
        assert_eq!(
            decode_portal_appearance_u32(Some(2)),
            MotionVote::NoPreference
        );
        assert_eq!(
            decode_portal_appearance_u32(Some(u32::MAX)),
            MotionVote::NoPreference
        );
        assert_eq!(decode_portal_appearance_u32(None), MotionVote::NoPreference);

        assert_eq!(decode_portal_gnome_bool(Some(false)), MotionVote::Reduce);
        assert_eq!(decode_portal_gnome_bool(Some(true)), MotionVote::Full);
        assert_eq!(decode_portal_gnome_bool(None), MotionVote::NoPreference);
    }

    #[test]
    fn combine_motion_votes_follows_reduce_wins_and_positive_full_rule() {
        // Empty or only NoPreference (e.g. appearance reduced-motion == 0 alone) -> None!
        assert_eq!(combine_motion_votes([]), None);
        assert_eq!(combine_motion_votes([MotionVote::NoPreference]), None);
        assert_eq!(
            combine_motion_votes([
                decode_portal_appearance_u32(Some(0)),
                MotionVote::NoPreference,
                MotionVote::NoPreference,
            ]),
            None
        );

        // Positive Full from enable-animations == true or gtk-enable-animations == true -> Some(false)
        // when no source says Reduce.
        assert_eq!(
            combine_motion_votes([
                decode_portal_appearance_u32(Some(0)),
                decode_portal_gnome_bool(Some(true)),
                MotionVote::NoPreference,
            ]),
            Some(false)
        );
        assert_eq!(
            combine_motion_votes([
                MotionVote::NoPreference,
                MotionVote::NoPreference,
                MotionVote::Full,
            ]),
            Some(false)
        );

        // ANY source saying Reduce wins -> Some(true), regardless of ordering.
        assert_eq!(
            combine_motion_votes([
                decode_portal_appearance_u32(Some(1)),
                decode_portal_gnome_bool(Some(true)),
                MotionVote::Full,
            ]),
            Some(true)
        );
        assert_eq!(
            combine_motion_votes([
                decode_portal_appearance_u32(Some(0)),
                decode_portal_gnome_bool(Some(false)),
                MotionVote::Full,
            ]),
            Some(true)
        );
        assert_eq!(
            combine_motion_votes([
                decode_portal_appearance_u32(Some(0)),
                decode_portal_gnome_bool(Some(true)),
                MotionVote::Reduce,
            ]),
            Some(true)
        );
    }

    #[test]
    fn gtk_settings_ini_parser_matches_glib_gkeyfile_and_gtk4_precedence() {
        // GLib GKeyFile rules: `#` comments only (`;` is NOT a comment), BOM, `[Settings]` group
        // scoping, case-sensitive `true`/`false`/`1`/`0` (`FALSE`/`TRUE`/`True`/`False` are
        // rejected), and last valid key inside `[Settings]` wins.
        assert_eq!(parse_gtk_settings_ini(""), MotionVote::NoPreference);
        assert_eq!(
            parse_gtk_settings_ini("\u{feff}# comment\n[Other]\ngtk-enable-animations=0\n"),
            MotionVote::NoPreference
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = 0\n"),
            MotionVote::Reduce
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = false\n"),
            MotionVote::Reduce
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = 1\n"),
            MotionVote::Full
        );
        assert_eq!(
            parse_gtk_settings_ini(
                "[Settings]\ngtk-theme-name=Adwaita\ngtk-enable-animations = true\n[Extra]\ngtk-enable-animations=0\n"
            ),
            MotionVote::Full
        );
        // Case-insensitive variants are NOT valid GKeyFile booleans.
        for non_gkeyfile_bool in ["FALSE", "False", "TRUE", "True", "yes", "no", "maybe"] {
            let ini = format!("[Settings]\ngtk-enable-animations = {non_gkeyfile_bool}\n");
            assert_eq!(
                parse_gtk_settings_ini(&ini),
                MotionVote::NoPreference,
                "{non_gkeyfile_bool:?} must not parse as a GKeyFile boolean"
            );
        }
        // `;` is NOT a comment starter or inline comment delimiter in GKeyFile.
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\n;gtk-enable-animations=false\n"),
            MotionVote::NoPreference
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations=false ; trailing\n"),
            MotionVote::NoPreference
        );
        assert_eq!(
            parse_gtk_settings_ini(
                "[Settings]\ngtk-enable-animations = 1\ngtk-enable-animations = false\n"
            ),
            MotionVote::Reduce
        );

        // Directory order: gtk-4.0/settings.ini wins over gtk-3.0/settings.ini when valid.
        let dir = TempDir::new("gtk-order");
        let gtk4 = dir.path.join("gtk-4.0");
        let gtk3 = dir.path.join("gtk-3.0");
        std::fs::create_dir_all(&gtk4).unwrap();
        std::fs::create_dir_all(&gtk3).unwrap();

        assert_eq!(
            read_gtk_reduced_motion_from_config_dir(&dir.path),
            MotionVote::NoPreference
        );

        std::fs::write(
            gtk3.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=0\n",
        )
        .unwrap();
        assert_eq!(
            read_gtk_reduced_motion_from_config_dir(&dir.path),
            MotionVote::Reduce
        );

        // gtk-4.0 without a valid GKeyFile boolean falls through to gtk-3.0.
        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=FALSE\n",
        )
        .unwrap();
        assert_eq!(
            read_gtk_reduced_motion_from_config_dir(&dir.path),
            MotionVote::Reduce
        );

        // gtk-4.0 with gtk-enable-animations=true overrides gtk-3.0's 0.
        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=true\n",
        )
        .unwrap();
        assert_eq!(
            read_gtk_reduced_motion_from_config_dir(&dir.path),
            MotionVote::Full
        );

        // gtk-4.0 with gtk-enable-animations=false overrides gtk-3.0's 1.
        std::fs::write(
            gtk3.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=1\n",
        )
        .unwrap();
        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=false\n",
        )
        .unwrap();
        assert_eq!(
            read_gtk_reduced_motion_from_config_dir(&dir.path),
            MotionVote::Reduce
        );
    }

    #[test]
    fn xdg_config_dir_resolution_respects_empty_and_relative_xdg_config_home() {
        let abs_xdg = std::env::temp_dir().join("custom-xdg");
        let home = std::env::temp_dir().join("user-home");

        assert_eq!(
            xdg_config_dir_from(Some(abs_xdg.as_os_str()), Some(home.as_os_str())),
            Some(abs_xdg)
        );
        assert_eq!(
            xdg_config_dir_from(Some(OsStr::new("")), Some(home.as_os_str())),
            Some(home.join(".config"))
        );
        assert_eq!(
            xdg_config_dir_from(Some(OsStr::new("relative/xdg")), Some(home.as_os_str())),
            Some(home.join(".config"))
        );
        assert_eq!(
            xdg_config_dir_from(None, Some(home.as_os_str())),
            Some(home.join(".config"))
        );
        assert_eq!(xdg_config_dir_from(None, None), None);
        assert_eq!(xdg_config_dir_from(None, Some(OsStr::new(""))), None);
    }

    #[test]
    fn run_with_timeout_bounds_slow_worker_thread() {
        assert_eq!(
            run_with_timeout(Duration::from_millis(200), || 42u32),
            Some(42)
        );

        // Worker blocks for 1.5 s unless released; `run_with_timeout(250 ms)` must time out with
        // `None` well under 1 s (deterministically killing `rx.recv()` mutants without load flake).
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let start = Instant::now();
        let res = run_with_timeout(Duration::from_millis(250), move || {
            let _ = release_rx.recv_timeout(Duration::from_millis(1_500));
            99u32
        });
        let elapsed = start.elapsed();
        let _ = release_tx.send(());
        assert_eq!(res, None, "worker exceeding timeout must return None");
        assert!(
            elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(1),
            "expected ~250 ms timeout (< 1 s), got {elapsed:?}"
        );
    }

    #[cfg(all(target_os = "linux", feature = "linux-portal"))]
    #[test]
    fn portal_zvariant_wire_decoding_handles_direct_and_nested_variants() {
        use zbus::zvariant::{LE, OwnedValue, Value, serialized::Context, to_bytes};

        fn roundtrip_dbus_variant(v: Value<'_>) -> OwnedValue {
            let ctxt = Context::new_dbus(LE, 0);
            let owned: OwnedValue = v.try_into().expect("into OwnedValue");
            let bytes = to_bytes(ctxt, &owned).expect("serialize variant");
            bytes
                .deserialize::<OwnedValue>()
                .expect("deserialize variant")
                .0
        }

        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::from(0u32))),
            MotionVote::NoPreference
        );
        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::from(1u32))),
            MotionVote::Reduce
        );
        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::from(2u32))),
            MotionVote::NoPreference
        );
        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::Value(Box::new(
                Value::from(1u32)
            )))),
            MotionVote::Reduce
        );
        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::from(1i32))),
            MotionVote::NoPreference
        );
        assert_eq!(
            decode_portal_appearance_owned(&roundtrip_dbus_variant(Value::from(true))),
            MotionVote::NoPreference
        );

        assert_eq!(
            decode_portal_gnome_owned(&roundtrip_dbus_variant(Value::from(false))),
            MotionVote::Reduce
        );
        assert_eq!(
            decode_portal_gnome_owned(&roundtrip_dbus_variant(Value::from(true))),
            MotionVote::Full
        );
        assert_eq!(
            decode_portal_gnome_owned(&roundtrip_dbus_variant(Value::Value(Box::new(
                Value::from(false)
            )))),
            MotionVote::Reduce
        );
        assert_eq!(
            decode_portal_gnome_owned(&roundtrip_dbus_variant(Value::from("false"))),
            MotionVote::NoPreference
        );
    }

    #[cfg(all(target_os = "linux", feature = "linux-portal"))]
    #[test]
    fn unresponsive_sasl_and_hello_unix_sockets_time_out_without_hanging() {
        use std::io::{ErrorKind, Read, Write};
        use std::os::unix::net::{UnixListener, UnixStream};

        fn accept_nonblocking(
            listener: &UnixListener,
            stop_rx: &std::sync::mpsc::Receiver<()>,
            deadline: Instant,
        ) -> Option<UnixStream> {
            while Instant::now() < deadline {
                if stop_rx.try_recv().is_ok() {
                    return None;
                }
                match listener.accept() {
                    Ok((stream, _)) => return Some(stream),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => return None,
                }
            }
            None
        }

        let dir = TempDir::new("portal-timeout");
        let gtk4 = dir.path.join("gtk-4.0");
        std::fs::create_dir_all(&gtk4).unwrap();

        // 1. Pre-SASL hang: socket accepts and never speaks; bounded by PORTAL_THREAD_TIMEOUT,
        //    falling back to gtk-4.0 Reduce. Nonblocking accept ensures cleanup never hangs even
        //    if no client connects.
        let sock1 = dir.path.join("hung-sasl.sock");
        let listener1 = UnixListener::bind(&sock1).unwrap();
        listener1.set_nonblocking(true).unwrap();
        let (stop_tx1, stop_rx1) = std::sync::mpsc::channel::<()>();
        let server1 = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            if let Some(_stream) = accept_nonblocking(&listener1, &stop_rx1, deadline) {
                let _ = stop_rx1.recv_timeout(Duration::from_secs(2));
            }
        });

        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=0\n",
        )
        .unwrap();
        let addr1 = format!("unix:path={}", sock1.display());
        let t0 = Instant::now();
        let got1 = query_linux(
            Some(&addr1),
            Some(&dir.path),
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        let elapsed1 = t0.elapsed();
        let _ = stop_tx1.send(());
        let _ = server1.join();
        assert_eq!(got1, Some(true));
        assert!(
            elapsed1 < Duration::from_secs(1),
            "hung pre-SASL socket took {elapsed1:?} (>= 1 s)"
        );

        // 2. Post-SASL `Hello` hang: socket completes SASL `AUTH` -> `OK` -> `BEGIN`, then never
        //    replies to `zbus`'s `org.freedesktop.DBus.Hello` inside `Builder::build().await`;
        //    bounded by PORTAL_THREAD_TIMEOUT and falls back to gtk-4.0 Full.
        let sock2 = dir.path.join("hung-hello.sock");
        let listener2 = UnixListener::bind(&sock2).unwrap();
        listener2.set_nonblocking(true).unwrap();
        let (stop_tx2, stop_rx2) = std::sync::mpsc::channel::<()>();
        let server2 = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            if let Some(mut stream) = accept_nonblocking(&listener2, &stop_rx2, deadline) {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut buf = [0u8; 256];
                if stream.read(&mut buf).is_ok() {
                    let _ = stream.write_all(b"OK 0123456789abcdef0123456789abcdef\r\n");
                    let _ = stream.flush();
                    let _ = stream.read(&mut buf);
                }
                let _ = stop_rx2.recv_timeout(Duration::from_secs(2));
            }
        });

        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-enable-animations=true\n",
        )
        .unwrap();
        let addr2 = format!("unix:path={}", sock2.display());
        let t1 = Instant::now();
        let got2 = query_linux(
            Some(&addr2),
            Some(&dir.path),
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        let elapsed2 = t1.elapsed();
        let _ = stop_tx2.send(());
        let _ = server2.join();
        assert_eq!(got2, Some(false));
        assert!(
            elapsed2 < Duration::from_secs(1),
            "hung post-SASL Hello socket took {elapsed2:?} (>= 1 s)"
        );

        // 3. Missing socket address + no GTK settings -> fast None.
        let missing_addr = format!("unix:path={}", dir.path.join("missing.sock").display());
        let t2 = Instant::now();
        let got3 = query_linux(
            Some(&missing_addr),
            None,
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        assert_eq!(got3, None);
        assert!(t2.elapsed() < Duration::from_secs(1));
    }

    #[cfg(all(target_os = "linux", feature = "linux-portal"))]
    mod answering_portal {
        use super::*;
        use futures_lite::StreamExt;
        use std::process::{Child, Command, Stdio};
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, Mutex};
        use zbus::zvariant::{OwnedValue, Value};

        #[derive(Clone, Copy, Default)]
        struct PortalReplyConfig {
            reduced_motion: Option<u32>,
            enable_animations: Option<bool>,
            v1_read_only: bool,
            hang_calls: bool,
        }

        struct FakePortalBus {
            _dir: TempDir,
            addr: String,
            state: Arc<Mutex<PortalReplyConfig>>,
            stop: Arc<AtomicBool>,
            daemon: Child,
            worker: Option<std::thread::JoinHandle<()>>,
        }

        impl FakePortalBus {
            fn start() -> Self {
                let dir = TempDir::new("dbus-portal");
                let sock = dir.path.join("bus.sock");
                let addr = format!("unix:path={}", sock.display());
                let mut daemon = Command::new("dbus-daemon")
                    .args([
                        "--session",
                        &format!("--address={addr}"),
                        "--nofork",
                        "--nopidfile",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("dbus-daemon must be installed to run linux-portal integration tests");

                let wait_deadline = Instant::now() + Duration::from_secs(3);
                while !sock.exists() {
                    if Instant::now() >= wait_deadline {
                        let _ = daemon.kill();
                        let _ = daemon.wait();
                        panic!("dbus-daemon socket did not appear within 3 s");
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }

                let state = Arc::new(Mutex::new(PortalReplyConfig::default()));
                let state_bg = Arc::clone(&state);
                let stop = Arc::new(AtomicBool::new(false));
                let stop_bg = Arc::clone(&stop);
                let addr_bg = addr.clone();
                let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);

                let worker = std::thread::spawn(move || {
                    futures_lite::future::block_on(async move {
                        let conn = zbus::connection::Builder::address(addr_bg.as_str())
                            .expect("valid test bus address")
                            .build()
                            .await
                            .expect("connect fake portal service to private dbus-daemon");
                        let mut stream = zbus::MessageStream::from(&conn);
                        conn.request_name("org.freedesktop.portal.Desktop")
                            .await
                            .expect("own org.freedesktop.portal.Desktop");
                        let _ = ready_tx.send(());

                        while let Some(Ok(msg)) = stream.next().await {
                            if stop_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            if msg.message_type() != zbus::message::Type::MethodCall {
                                continue;
                            }
                            let hdr = msg.header();
                            if hdr.path().map(|p| p.as_str())
                                != Some("/org/freedesktop/portal/desktop")
                                || hdr.interface().map(|i| i.as_str())
                                    != Some("org.freedesktop.portal.Settings")
                            {
                                continue;
                            }
                            let member = hdr.member().map(|m| m.as_str());
                            if member != Some("ReadOne") && member != Some("Read") {
                                let _ = conn
                                    .reply_error(
                                        &hdr,
                                        "org.freedesktop.DBus.Error.UnknownMethod",
                                        &"Unknown method",
                                    )
                                    .await;
                                continue;
                            }
                            let Ok((ns, key)) = msg.body().deserialize::<(String, String)>() else {
                                continue;
                            };
                            let cfg = *state_bg.lock().unwrap();
                            if cfg.hang_calls {
                                let hang_until = Instant::now() + Duration::from_secs(2);
                                while Instant::now() < hang_until
                                    && !stop_bg.load(Ordering::Relaxed)
                                {
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                continue;
                            }
                            if member == Some("ReadOne") && cfg.v1_read_only {
                                let _ = conn
                                    .reply_error(
                                        &hdr,
                                        "org.freedesktop.DBus.Error.UnknownMethod",
                                        &"ReadOne unsupported on v1 portal",
                                    )
                                    .await;
                                continue;
                            }
                            let found: Option<Value<'static>> = match (ns.as_str(), key.as_str()) {
                                ("org.freedesktop.appearance", "reduced-motion") => {
                                    cfg.reduced_motion.map(Value::U32)
                                }
                                ("org.gnome.desktop.interface", "enable-animations") => {
                                    cfg.enable_animations.map(Value::Bool)
                                }
                                _ => None,
                            };
                            match found {
                                Some(v) => {
                                    let wire = if member == Some("Read") {
                                        Value::Value(Box::new(v))
                                    } else {
                                        v
                                    };
                                    let owned = OwnedValue::try_from(wire).unwrap();
                                    let _ = conn.reply(&hdr, &owned).await;
                                }
                                None => {
                                    let _ = conn
                                        .reply_error(
                                            &hdr,
                                            "org.freedesktop.portal.Error.NotFound",
                                            &"Requested setting not found",
                                        )
                                        .await;
                                }
                            }
                        }
                    });
                });

                ready_rx
                    .recv_timeout(Duration::from_secs(3))
                    .expect("fake portal service must acquire bus name within 3 s");

                Self {
                    _dir: dir,
                    addr,
                    state,
                    stop,
                    daemon,
                    worker: Some(worker),
                }
            }

            fn set(&self, cfg: PortalReplyConfig) {
                *self.state.lock().unwrap() = cfg;
            }
        }

        impl Drop for FakePortalBus {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::SeqCst);
                let _ = self.daemon.kill();
                let _ = self.daemon.wait();
                if let Some(worker) = self.worker.take() {
                    let _ = worker.join();
                }
            }
        }

        fn expected_linux_result(
            rm: Option<u32>,
            ea: Option<bool>,
            ini: Option<bool>,
        ) -> Option<bool> {
            let reduce = rm == Some(1) || ea == Some(false) || ini == Some(false);
            let full = ea == Some(true) || ini == Some(true);
            if reduce {
                Some(true)
            } else if full {
                Some(false)
            } else {
                None
            }
        }

        #[test]
        fn answering_portal_36_case_matrix_read_fallback_and_post_hello_method_timeout() {
            let bus = FakePortalBus::start();
            let cfg_root = TempDir::new("portal-ini-matrix");
            let ini_empty = cfg_root.path.join("empty");
            let ini_true = cfg_root.path.join("true");
            let ini_false = cfg_root.path.join("false");
            std::fs::create_dir_all(ini_empty.join("gtk-4.0")).unwrap();
            std::fs::create_dir_all(ini_true.join("gtk-4.0")).unwrap();
            std::fs::create_dir_all(ini_false.join("gtk-4.0")).unwrap();
            std::fs::write(
                ini_true.join("gtk-4.0/settings.ini"),
                "[Settings]\ngtk-enable-animations=true\n",
            )
            .unwrap();
            std::fs::write(
                ini_false.join("gtk-4.0/settings.ini"),
                "[Settings]\ngtk-enable-animations=false\n",
            )
            .unwrap();

            let inis = [
                (None, &ini_empty),
                (Some(true), &ini_true),
                (Some(false), &ini_false),
            ];

            // 1. Full 36-case matrix (`ReadOne`) through unified production `query_linux`.
            for rm in [Some(1u32), Some(0), Some(2), None] {
                for ea in [Some(true), Some(false), None] {
                    bus.set(PortalReplyConfig {
                        reduced_motion: rm,
                        enable_animations: ea,
                        v1_read_only: false,
                        hang_calls: false,
                    });
                    for (ini_val, ini_dir) in inis {
                        let got = query_linux(
                            Some(&bus.addr),
                            Some(ini_dir),
                            PORTAL_THREAD_TIMEOUT,
                            PORTAL_METHOD_TIMEOUT,
                        );
                        let want = expected_linux_result(rm, ea, ini_val);
                        assert_eq!(
                            got, want,
                            "ReadOne mismatch for rm={rm:?} ea={ea:?} ini={ini_val:?}"
                        );
                    }
                }
            }

            // 2. Older v1 portal (`ReadOne` returns `UnknownMethod`, `Read` answers with nested
            //    `Variant(Variant(...))`).
            for (rm, ea, ini_val, ini_dir) in [
                (Some(1u32), None, Some(true), &ini_true),
                (Some(0), Some(true), None, &ini_empty),
                (Some(0), Some(false), Some(true), &ini_true),
                (Some(0), None, None, &ini_empty),
            ] {
                bus.set(PortalReplyConfig {
                    reduced_motion: rm,
                    enable_animations: ea,
                    v1_read_only: true,
                    hang_calls: false,
                });
                let got = query_linux(
                    Some(&bus.addr),
                    Some(ini_dir),
                    PORTAL_THREAD_TIMEOUT,
                    PORTAL_METHOD_TIMEOUT,
                );
                let want = expected_linux_result(rm, ea, ini_val);
                assert_eq!(
                    got, want,
                    "v1 Read fallback mismatch for rm={rm:?} ea={ea:?} ini={ini_val:?}"
                );
            }

            // 3. Genuine post-`Hello` `method_timeout`: `dbus-daemon` completes SASL + `Hello`
            //    immediately, while `org.freedesktop.portal.Desktop` sleeps without replying to
            //    `ReadOne`. Even with a 3 s `thread_timeout`, `method_timeout(150 ms)` bounds both
            //    portal calls in well under 1 s and falls back to `settings.ini`.
            bus.set(PortalReplyConfig {
                reduced_motion: Some(1),
                enable_animations: Some(false),
                v1_read_only: false,
                hang_calls: true,
            });
            let t0 = Instant::now();
            let got_method_timeout = query_linux(
                Some(&bus.addr),
                Some(&ini_true),
                Duration::from_secs(3),
                Duration::from_millis(150),
            );
            let elapsed_method = t0.elapsed();
            assert_eq!(got_method_timeout, Some(false));
            assert!(
                elapsed_method < Duration::from_secs(1),
                "post-Hello method_timeout did not fire (< 1 s expected with 3 s thread_timeout), got {elapsed_method:?}"
            );

            // Also verify production `(PORTAL_THREAD_TIMEOUT, PORTAL_METHOD_TIMEOUT)` on the
            // same post-`Hello` stalled portal.
            let t1 = Instant::now();
            let got_prod_timeout = query_linux(
                Some(&bus.addr),
                Some(&ini_false),
                PORTAL_THREAD_TIMEOUT,
                PORTAL_METHOD_TIMEOUT,
            );
            assert_eq!(got_prod_timeout, Some(true));
            assert!(t1.elapsed() < Duration::from_secs(1));
        }
    }
}
