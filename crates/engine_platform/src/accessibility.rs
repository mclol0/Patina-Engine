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
//!   `None` on WinRT error).
//! - **macOS:** `NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()`.
//! - **Linux:** combines optional XDG Desktop Portal D-Bus settings (when the off-by-default
//!   `linux-portal` feature is enabled: `org.freedesktop.portal.Settings.ReadOne` for
//!   `("org.freedesktop.appearance", "reduced-motion")` and
//!   `("org.gnome.desktop.interface", "enable-animations")` on a bounded `250 ms` helper thread
//!   with a `200 ms` D-Bus method timeout) with `$XDG_CONFIG_HOME` (default `$HOME/.config`)
//!   `gtk-4.0/settings.ini` before `gtk-3.0/settings.ini` (`[Settings] gtk-enable-animations`).
//!   Returns `Some(true)` if any source requests reduced motion, `Some(false)` only when at least
//!   one source positively reports animations enabled (`enable-animations == true` or
//!   `gtk-enable-animations == true`) and none requests reduced motion (`reduced-motion == 0`
//!   alone means "no preference" and yields `None`), and `None` otherwise.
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
/// reported as enabled, and `None` where unknown. Cached after the first call; never panics.
#[cfg(not(target_arch = "wasm32"))]
pub fn prefers_reduced_motion() -> Option<bool> {
    static CACHED: OnceLock<Option<bool>> = OnceLock::new();
    *CACHED.get_or_init(query_native_reduced_motion)
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
fn query_native_reduced_motion() -> Option<bool> {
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
fn query_native_reduced_motion() -> Option<bool> {
    let portal_votes = query_linux_portal_default();
    if portal_votes.contains(&MotionVote::Reduce) {
        return Some(true);
    }
    let gtk_vote = xdg_config_dir_from(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .map_or(MotionVote::NoPreference, |dir| {
        read_gtk_reduced_motion_from_config_dir(&dir)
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
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionVote {
    /// Source was absent, errored, timed out, or reported "no preference"
    /// (`org.freedesktop.appearance` `reduced-motion == 0`).
    NoPreference,
    /// Source positively reported full animations enabled (`enable-animations == true`
    /// or `gtk-enable-animations == true`).
    Full,
    /// Source positively requested reduced motion (`reduced-motion == 1`,
    /// `enable-animations == false`, or `gtk-enable-animations == false`).
    Reduce,
}

/// Combines observations across Linux desktop sources:
/// - `Some(true)` if any source reported [`MotionVote::Reduce`];
/// - `Some(false)` only when at least one source positively reported [`MotionVote::Full`] and
///   none reported [`MotionVote::Reduce`];
/// - `None` otherwise (`reduced-motion == 0` alone is `None`, never `Some(false)`).
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(all(target_os = "linux", feature = "linux-portal"), test))]
fn decode_portal_appearance_u32(value: Option<u32>) -> MotionVote {
    match value {
        Some(1) => MotionVote::Reduce,
        _ => MotionVote::NoPreference,
    }
}

/// Maps `org.gnome.desktop.interface` `enable-animations` (`bool`) to a [`MotionVote`]:
/// `false` = reduce; `true` = animations enabled (`Full`); missing/error = `NoPreference`.
#[cfg(any(all(target_os = "linux", feature = "linux-portal"), test))]
fn decode_portal_gnome_bool(value: Option<bool>) -> MotionVote {
    match value {
        Some(false) => MotionVote::Reduce,
        Some(true) => MotionVote::Full,
        None => MotionVote::NoPreference,
    }
}

/// Resolves the XDG base config directory from `XDG_CONFIG_HOME` (if non-empty and absolute)
/// else `$HOME/.config`.
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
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

/// Parses `[Settings] gtk-enable-animations` from a GTK `settings.ini` file.
#[cfg(any(target_os = "linux", test))]
fn parse_gtk_settings_ini(contents: &str) -> MotionVote {
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let mut in_settings = false;
    let mut result = MotionVote::NoPreference;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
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
        if val == "0" || val.eq_ignore_ascii_case("false") {
            result = MotionVote::Reduce;
        } else if val == "1" || val.eq_ignore_ascii_case("true") {
            result = MotionVote::Full;
        }
    }
    result
}

/// Runs `work` on a dedicated helper thread and waits up to `timeout` on a bounded channel.
/// Returns `None` if thread creation fails, `work` panics, or `timeout` elapses.
#[cfg(any(all(target_os = "linux", feature = "linux-portal"), test))]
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

#[cfg(all(target_os = "linux", not(feature = "linux-portal")))]
fn query_linux_portal_default() -> [MotionVote; 2] {
    [MotionVote::NoPreference, MotionVote::NoPreference]
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
const PORTAL_THREAD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
const PORTAL_METHOD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
fn query_linux_portal_default() -> [MotionVote; 2] {
    run_with_timeout(PORTAL_THREAD_TIMEOUT, || {
        futures_lite::future::block_on(async {
            let Ok(builder) = zbus::connection::Builder::session() else {
                return [MotionVote::NoPreference, MotionVote::NoPreference];
            };
            query_portal_with_builder(builder, PORTAL_METHOD_TIMEOUT).await
        })
    })
    .unwrap_or([MotionVote::NoPreference, MotionVote::NoPreference])
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
fn unwrap_portal_value<'a>(
    mut value: &'a zbus::zvariant::Value<'a>,
) -> &'a zbus::zvariant::Value<'a> {
    while let zbus::zvariant::Value::Value(inner) = value {
        value = inner;
    }
    value
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
fn decode_portal_appearance_owned(owned: &zbus::zvariant::OwnedValue) -> MotionVote {
    let raw = match unwrap_portal_value(owned) {
        zbus::zvariant::Value::U32(n) => Some(*n),
        _ => None,
    };
    decode_portal_appearance_u32(raw)
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
fn decode_portal_gnome_owned(owned: &zbus::zvariant::OwnedValue) -> MotionVote {
    let raw = match unwrap_portal_value(owned) {
        zbus::zvariant::Value::Bool(b) => Some(*b),
        _ => None,
    };
    decode_portal_gnome_bool(raw)
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
async fn portal_read_one(
    conn: &zbus::Connection,
    namespace: &str,
    key: &str,
) -> Option<zbus::zvariant::OwnedValue> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &(namespace, key),
        )
        .await
        .ok()?;
    reply
        .body()
        .deserialize::<zbus::zvariant::OwnedValue>()
        .ok()
}

#[cfg(all(target_os = "linux", feature = "linux-portal"))]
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

#[cfg(all(test, target_os = "linux", feature = "linux-portal"))]
fn query_linux_with_address_and_dir(
    dbus_address: &str,
    config_dir: Option<&std::path::Path>,
    thread_timeout: std::time::Duration,
    method_timeout: std::time::Duration,
) -> Option<bool> {
    let addr = dbus_address.to_owned();
    let portal_votes = run_with_timeout(thread_timeout, move || {
        futures_lite::future::block_on(async move {
            let Ok(builder) = zbus::connection::Builder::address(addr.as_str()) else {
                return [MotionVote::NoPreference, MotionVote::NoPreference];
            };
            query_portal_with_builder(builder, method_timeout).await
        })
    })
    .unwrap_or([MotionVote::NoPreference, MotionVote::NoPreference]);
    if portal_votes.contains(&MotionVote::Reduce) {
        return Some(true);
    }
    let gtk_vote = config_dir.map_or(MotionVote::NoPreference, |dir| {
        read_gtk_reduced_motion_from_config_dir(dir)
    });
    combine_motion_votes([portal_votes[0], portal_votes[1], gtk_vote])
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
    fn prefers_reduced_motion_returns_quickly_and_cached_consistently() {
        let start = Instant::now();
        let first = prefers_reduced_motion();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "prefers_reduced_motion took {elapsed:?} (> 500 ms)"
        );
        let second = prefers_reduced_motion();
        assert_eq!(first, second);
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
    fn gtk_settings_ini_parser_and_gtk4_before_gtk3_precedence() {
        // Comments, whitespace, BOM, non-[Settings] groups, and last-key-wins inside [Settings].
        assert_eq!(parse_gtk_settings_ini(""), MotionVote::NoPreference);
        assert_eq!(
            parse_gtk_settings_ini("\u{feff}# comment\n; semi\n[Other]\ngtk-enable-animations=0\n"),
            MotionVote::NoPreference
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = 0\n"),
            MotionVote::Reduce
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = FALSE\n"),
            MotionVote::Reduce
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = 1\n"),
            MotionVote::Full
        );
        assert_eq!(
            parse_gtk_settings_ini(
                "[Settings]\ngtk-theme-name=Adwaita\ngtk-enable-animations = True\n[Extra]\ngtk-enable-animations=0\n"
            ),
            MotionVote::Full
        );
        assert_eq!(
            parse_gtk_settings_ini("[Settings]\ngtk-enable-animations = maybe\n"),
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

        // gtk-4.0 without gtk-enable-animations falls through to gtk-3.0.
        std::fs::write(
            gtk4.join("settings.ini"),
            "[Settings]\ngtk-application-prefer-dark-theme=1\n",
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
        // Empty XDG_CONFIG_HOME (used in isolated GPU test harnesses) falls back to $HOME/.config.
        assert_eq!(
            xdg_config_dir_from(Some(OsStr::new("")), Some(home.as_os_str())),
            Some(home.join(".config"))
        );
        // Relative XDG_CONFIG_HOME is ignored per XDG Base Directory Specification.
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

        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let start = Instant::now();
        let res = run_with_timeout(Duration::from_millis(60), move || {
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
            99u32
        });
        let elapsed = start.elapsed();
        let _ = release_tx.send(());
        assert_eq!(res, None);
        assert!(
            elapsed < Duration::from_millis(200),
            "run_with_timeout took {elapsed:?}"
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

        // Appearance reduced-motion: 0 -> NoPreference, 1 -> Reduce, 2 -> NoPreference, wrong type -> NoPreference.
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

        // GNOME enable-animations: false -> Reduce, true -> Full, nested Variant -> unwrapped, wrong type -> NoPreference.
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
    fn unresponsive_unix_socket_times_out_under_350ms_and_falls_back_to_gtk_ini() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixListener;

        let dir = TempDir::new("portal-timeout");
        let gtk4 = dir.path.join("gtk-4.0");
        std::fs::create_dir_all(&gtk4).unwrap();

        // 1. Socket accepts and never speaks (hangs during D-Bus SASL handshake); falls back to gtk-4.0 Reduce.
        let sock1 = dir.path.join("hung-sasl.sock");
        let listener1 = UnixListener::bind(&sock1).unwrap();
        let (stop_tx1, stop_rx1) = std::sync::mpsc::channel::<()>();
        let server1 = std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener1.accept() {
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
        let got1 = query_linux_with_address_and_dir(
            &addr1,
            Some(&dir.path),
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        let elapsed1 = t0.elapsed();
        let _ = stop_tx1.send(());
        let _ = server1.join();
        assert_eq!(got1, Some(true));
        assert!(
            elapsed1 < Duration::from_millis(350),
            "hung SASL socket took {elapsed1:?} (>= 350 ms)"
        );

        // 2. Socket completes SASL AUTH -> OK + BEGIN, then never answers Hello / ReadOne
        //    (exercises zbus method_timeout + thread timeout); falls back to gtk-4.0 Full / None.
        let sock2 = dir.path.join("hung-method.sock");
        let listener2 = UnixListener::bind(&sock2).unwrap();
        let (stop_tx2, stop_rx2) = std::sync::mpsc::channel::<()>();
        let server2 = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener2.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut buf = [0u8; 256];
                // Read NUL + AUTH line, reply OK, then hold open after BEGIN without replying to Hello.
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
        let got2 = query_linux_with_address_and_dir(
            &addr2,
            Some(&dir.path),
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        let elapsed2 = t1.elapsed();
        let _ = stop_tx2.send(());
        let _ = server2.join();
        assert_eq!(got2, Some(false));
        assert!(
            elapsed2 < Duration::from_millis(350),
            "hung method socket took {elapsed2:?} (>= 350 ms)"
        );

        // 3. Non-existent socket address + no GTK settings -> fast None.
        let missing_addr = format!("unix:path={}", dir.path.join("missing.sock").display());
        let t2 = Instant::now();
        let got3 = query_linux_with_address_and_dir(
            &missing_addr,
            None,
            PORTAL_THREAD_TIMEOUT,
            PORTAL_METHOD_TIMEOUT,
        );
        assert_eq!(got3, None);
        assert!(t2.elapsed() < Duration::from_millis(350));
    }
}
