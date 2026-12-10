use super::{MAX_FRAMES, Receipt, Shared};
use crate::sha256_hex;
use std::{
    backtrace::Backtrace,
    fmt::{self, Write},
    panic::{self, PanicHookInfo},
    sync::{Arc, Mutex, Once, Weak, atomic::Ordering},
};

static HOOK: Once = Once::new();
static ACTIVE: Mutex<Weak<Shared>> = Mutex::new(Weak::new());

pub(super) fn install(shared: &Arc<Shared>) -> Result<(), String> {
    if std::thread::panicking() {
        return Err("install crash capture during startup".into());
    }
    HOOK.call_once(|| {
        let prior = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let current = ACTIVE.try_lock().ok().and_then(|w| w.upgrade());
            if let Some(owner) = current {
                capture(&owner, info);
            }
            prior(info);
        }));
    });
    let mut active = ACTIVE
        .lock()
        .map_err(|_| "crash hook registry unavailable")?;
    if active
        .upgrade()
        .is_some_and(|old| !Arc::ptr_eq(&old, shared))
    {
        return Err("a crash recorder is already armed".into());
    }
    *active = Arc::downgrade(shared);
    Ok(())
}
struct TraceText(String);
impl Write for TraceText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        const LIMIT: usize = 16 << 10;
        let room = LIMIT - self.0.len();
        if s.len() <= room {
            self.0.push_str(s);
            return Ok(());
        }
        self.0.push_str(&s[..s.floor_char_boundary(room)]);
        Err(fmt::Error)
    }
}
fn capture(shared: &Shared, info: &PanicHookInfo<'_>) {
    if shared.captured.swap(true, Ordering::AcqRel) {
        return;
    }
    let published = shared.receipt.load(Ordering::Acquire);
    let mut trace = TraceText(String::new());
    let _ = write!(trace, "{}", Backtrace::force_capture());
    let frames = trace
        .0
        .lines()
        .filter_map(|line| {
            let (rank, symbol) = line.trim().split_once(':')?;
            rank.parse::<u32>().ok()?;
            let mut symbol = symbol.trim();
            if symbol.starts_with("0x") {
                symbol = symbol.split_once(" - ").map_or("unknown", |(_, s)| s);
            }
            (!symbol.is_empty()).then(|| sha256_hex(symbol.as_bytes()))
        })
        .take(MAX_FRAMES)
        .collect();
    let location = info.location().map(|loc| super::Site {
        // The basename digest is stable across different users' checkout locations.
        file_hash: sha256_hex(
            loc.file()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .as_bytes(),
        ),
        line: loc.line(),
        column: loc.column(),
    });
    let report = Receipt {
        build: shared.build.clone(),
        version: 1,
        slot: (published >> 63) as u8,
        ticks: ((published >> 32) & 0x7fff_ffff) as u32,
        bytes: (published & 0xffff_ffff) as u32,
        location,
        frames,
        start_hash: String::new(),
        journal_hash: String::new(),
    };
    // A missing completion marker means the capture did not finish, including after I/O failure.
    let _ = super::complete(&shared.dir, report);
}
