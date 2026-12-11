//! Bounded local Rust panic capture. A game opts in and records its mapped fixed-tick inputs.
//! Two generations bound storage cost while preserving a replayable, previously completed prefix.
mod hook;
mod policy;
use crate::{
    generate_comment_id, is_valid_comment_id,
    replay::{self, JournalWriter, ReplayGame, ReplayReport, SessionHeader},
};
pub use policy::{CrashPolicy, Field, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

const MAX_FILES: usize = 8;
const MAX_JOURNAL: usize = 1 << 20;
const MAX_FRAME: usize = 8 << 10;
const MAX_START: usize = 32 << 10;
const MAX_TICKS: u32 = 3600;
const MAX_FRAMES: usize = 32;
const MARKER: &str = "crash.json";
const MARKER_TEMP: &str = "crash-pending.json";
struct Shared {
    build: crate::BuildProvenanceV1,
    dir: PathBuf,
    receipt: AtomicU64,
    captured: AtomicBool,
}
impl Drop for Shared {
    fn drop(&mut self) {
        if !self.captured.load(Ordering::Acquire) {
            for slot in 0..=1 {
                for filename in [start_name(slot), journal_name(slot)] {
                    let _ = fs::remove_file(self.dir.join(filename));
                }
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub file_hash: String,
    pub line: u32,
    pub column: u32,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    build: crate::BuildProvenanceV1,
    version: u32,
    slot: u8,
    ticks: u32,
    bytes: u32,
    start_hash: String,
    journal_hash: String,
    location: Option<Site>,
    frames: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    base_tick: u64,
    save: Value,
    settings: Value,
}
fn start_name(slot: u8) -> &'static str {
    if slot == 0 {
        "start-0.json"
    } else {
        "start-1.json"
    }
}
fn journal_name(slot: u8) -> &'static str {
    if slot == 0 {
        "journal-0.jsonl"
    } else {
        "journal-1.jsonl"
    }
}
fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::DirBuilder::new().create(path)
    }
}
fn file(path: &Path, new: bool) -> io::Result<File> {
    if !new && fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(io::Error::other("invalid crash generation file"));
    }
    let mut o = OpenOptions::new();
    o.write(true);
    if new {
        o.create_new(true);
    } else {
        o.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}
fn prefix(dir: &Path, m: &Receipt) -> Result<Vec<u8>, String> {
    let mut journal = Vec::new();
    open_regular(&dir.join(journal_name(m.slot)))?
        .take(m.bytes.into())
        .read_to_end(&mut journal)
        .map_err(|e| e.to_string())?;
    if journal.len() != m.bytes as usize || !journal.ends_with(b"\n") {
        return Err("incomplete crash journal prefix".into());
    }
    Ok(journal)
}
fn complete(dir: &Path, mut m: Receipt) -> io::Result<()> {
    let start = bounded(&dir.join(start_name(m.slot)), MAX_START).map_err(io::Error::other)?;
    let journal = prefix(dir, &m).map_err(io::Error::other)?;
    m.start_hash = crate::sha256_hex(&start);
    m.journal_hash = crate::sha256_hex(&journal);
    let mut f = file(&dir.join(MARKER_TEMP), true)?;
    serde_json::to_writer(&mut f, &m)?;
    f.sync_all()?;
    drop(f);
    fs::rename(dir.join(MARKER_TEMP), dir.join(MARKER))
}
fn open_regular(path: &Path) -> Result<File, String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err("missing or irregular crash artifact".into());
    }
    File::open(path).map_err(|e| e.to_string())
}
fn bounded(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    open_regular(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() > max {
        return Err("crash artifact exceeds limit".into());
    }
    Ok(out)
}
struct Limited {
    f: File,
    used: u32,
}
impl Write for Limited {
    fn write(&mut self, s: &[u8]) -> io::Result<usize> {
        if s.len() > MAX_JOURNAL - self.used as usize {
            return Err(io::Error::other("crash journal at capacity"));
        }
        let n = self.f.write(s)?;
        self.used += n as u32;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.f.flush()
    }
}
fn generation(
    dir: &Path,
    slot: u8,
    header: &SessionHeader,
    start: Start,
) -> Result<JournalWriter<Limited>, String> {
    let bytes = serde_json::to_vec(&start).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_START {
        return Err("crash snapshot exceeds 32 KiB".into());
    }
    file(&dir.join(start_name(slot)), false)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| e.to_string())?;
    let journal = file(&dir.join(journal_name(slot)), false).map_err(|e| e.to_string())?;
    JournalWriter::new(
        Limited {
            f: journal,
            used: 0,
        },
        header.clone(),
    )
}
/// A single game-thread writer, independent of panic-hook inspection on other threads.
pub struct CrashRecorder {
    // Close the last open journal before cleaning up the directory on normal shutdown.
    writer: JournalWriter<Limited>,
    shared: Arc<Shared>,
    header: SessionHeader,
    policy: CrashPolicy,
    settings: Value,
    slot: u8,
    base: u64,
    local: u32,
    failed: bool,
}
impl CrashRecorder {
    /// Open a private session in an explicitly chosen local parent directory. Only eight
    /// sessions are retained there; move completed bundles out to make room.
    pub fn start(
        root: &Path,
        header: SessionHeader,
        policy: CrashPolicy,
        save: &Value,
        settings: &Value,
    ) -> Result<Self, String> {
        policy.validate(&header)?;
        let save = policy::fields(save, policy.save)?;
        let settings = policy::fields(settings, policy.settings)?;
        if !root.exists()
            && let Err(e) = private_dir(root)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.to_string());
        }
        if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            return Err("crash root must be a local directory".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        // Serialize admission across recorder processes to enforce the on-disk session limit.
        let lock_path = root.join(".capture.lock");
        if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
            return Err("irregular crash admission lock".into());
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let lock = opts.open(lock_path).map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        let mut count = 0;
        for (i, entry) in fs::read_dir(&root).map_err(|e| e.to_string())?.enumerate() {
            if i >= 128 {
                return Err("crash directory has too many unrelated entries".into());
            }
            if entry
                .map_err(|e| e.to_string())?
                .file_name()
                .to_str()
                .is_some_and(is_valid_comment_id)
            {
                count += 1;
            }
        }
        if count >= MAX_FILES {
            return Err("crash directory contains eight sessions; move completed bundles before arming another".into());
        }
        let dir = root.join(generate_comment_id(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        ));
        private_dir(&dir).map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared {
            build: header.build.clone(),
            dir,
            receipt: 0.into(),
            captured: false.into(),
        });
        let writer = generation(
            &shared.dir,
            0,
            &header,
            Start {
                base_tick: 0,
                save,
                settings: settings.clone(),
            },
        )?;
        shared
            .receipt
            .store(u64::from(writer.output().used), Ordering::Release);
        Ok(Self {
            shared,
            writer,
            header,
            policy,
            settings,
            slot: 0,
            base: 0,
            local: 0,
            failed: false,
        })
    }
    /// Install the process-global Rust panic hook once. It chains the prior hook, preserving
    /// the host's console behavior. The first observed panic freezes this session.
    pub fn arm(&self) -> Result<(), String> {
        hook::install(&self.shared)
    }
    pub fn directory(&self) -> &Path {
        &self.shared.dir
    }
    /// Record one successful absolute tick. The game supplies canonical state on checksum ticks
    /// and a restorable, allowlisted start snapshot only when the rolling generation rotates.
    pub fn record(
        &mut self,
        tick: u64,
        input: &Value,
        intents: &[Value],
        state: impl FnOnce() -> Result<Value, String>,
        snapshot: impl FnOnce() -> Result<Value, String>,
    ) -> Result<(), String> {
        if self.failed {
            return Err(
                "crash generation previously failed; the last completed prefix is retained".into(),
            );
        }
        if self.shared.captured.load(Ordering::Acquire) {
            return Err("crash session is frozen".into());
        }
        let next = self.local + 1;
        if self.base.checked_add(u64::from(next)) != Some(tick) || intents.len() > 32 {
            return Err("expected the next fixed tick and at most 32 intents".into());
        }
        let input = policy::fields(input, self.policy.input)?;
        let intents = intents
            .iter()
            .map(|v| policy::fields(v, self.policy.intent))
            .collect::<Result<Vec<_>, _>>()?;
        if serde_json::to_vec(&(&input, &intents))
            .map_err(|e| e.to_string())?
            .len()
            > MAX_FRAME
        {
            return Err("mapped crash input exceeds 8 KiB".into());
        }
        self.writer.record(u64::from(next), &input, &intents, || {
            let v = state()?;
            bounded_state(&v)?;
            Ok(v)
        })?;
        self.local = next;
        let used = self.writer.output().used;
        self.shared.receipt.store(
            (u64::from(self.slot) << 63) | (u64::from(self.local) << 32) | u64::from(used),
            Ordering::Release,
        );
        if self.local >= MAX_TICKS || used as usize >= MAX_JOURNAL - 2 * MAX_FRAME {
            self.failed = true;
            let save = policy::fields(&snapshot()?, self.policy.save)?;
            let slot = 1 - self.slot;
            self.writer = generation(
                &self.shared.dir,
                slot,
                &self.header,
                Start {
                    base_tick: tick,
                    save,
                    settings: self.settings.clone(),
                },
            )?;
            self.base = tick;
            self.local = 0;
            self.slot = slot;
            self.failed = false;
        }
        Ok(())
    }
}
/// A locally reopened, bounded snapshot. Reads only the journal prefix published before panic.
pub struct CrashBundle {
    start: Start,
    marker: Receipt,
    journal: Vec<u8>,
}
impl CrashBundle {
    pub fn open(dir: &Path) -> Result<Self, String> {
        if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
            return Err("expected a local crash directory".into());
        }
        let marker: Receipt = serde_json::from_slice(&bounded(&dir.join(MARKER), 16 << 10)?)
            .map_err(|e| e.to_string())?;
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        if !policy::valid_build(&marker.build)
            || marker.version != 1
            || marker.ticks > MAX_TICKS
            || marker.slot > 1
            || marker.bytes as usize > MAX_JOURNAL
            || marker.frames.len() > MAX_FRAMES
            || marker.frames.iter().any(|s| !hash(s))
            || marker
                .location
                .as_ref()
                .is_some_and(|s| !hash(&s.file_hash))
        {
            return Err("invalid crash receipt".into());
        }
        let bytes = bounded(&dir.join(start_name(marker.slot)), MAX_START)?;
        let journal = prefix(dir, &marker)?;
        if crate::sha256_hex(&bytes) != marker.start_hash
            || crate::sha256_hex(&journal) != marker.journal_hash
        {
            return Err("crash replay integrity check failed".into());
        }
        let start: Start = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        start
            .base_tick
            .checked_add(u64::from(marker.ticks))
            .ok_or("invalid crash tick range")?;
        Ok(Self {
            start,
            marker,
            journal,
        })
    }
    /// Only allowlisted receipt fields are exposed. Save data, settings, paths and messages
    /// are never copied into this diagnostic summary.
    pub fn inspect(&self) -> Value {
        json!({"version":1,"build":self.marker.build,"from_tick":self.start.base_tick.to_string(),"through_tick":(self.start.base_tick+u64::from(self.marker.ticks)).to_string(),"journal_bytes":self.marker.bytes,"journal_sha256":self.marker.journal_hash,"panic_site":self.marker.location,"stack_frame_hashes":self.marker.frames})
    }
    pub fn verify<G: ReplayGame>(
        &self,
        policy: &CrashPolicy,
        restore: impl FnOnce(&SessionHeader, u64, Value, &Value) -> Result<G, String>,
    ) -> Result<(G, ReplayReport), String> {
        struct Absolute<'a, G> {
            game: G,
            base: u64,
            policy: &'a CrashPolicy,
        }
        impl<G: ReplayGame> ReplayGame for Absolute<'_, G> {
            fn step(&mut self, tick: u64, input: &Value, intents: &[Value]) -> Result<(), String> {
                if intents.len() > 32 {
                    return Err("too many recorded intents".into());
                }
                let input = policy::fields(input, self.policy.input)?;
                let mapped = intents
                    .iter()
                    .map(|v| policy::fields(v, self.policy.intent))
                    .collect::<Result<Vec<_>, _>>()?;
                self.game.step(self.base + tick, &input, &mapped)
            }
            fn canonical_state(&self) -> Result<Value, String> {
                let state = self.game.canonical_state()?;
                bounded_state(&state)?;
                Ok(state)
            }
        }
        let base = self.start.base_tick;
        let save = serde_json::to_vec(&self.start.save).map_err(|e| e.to_string())?;
        let (absolute, report) = replay::verify(
            Cursor::new(save),
            Cursor::new(&self.journal),
            u64::from(self.marker.ticks),
            |h, s| {
                policy.validate(h)?;
                if h.build != self.marker.build {
                    return Err("replay build provenance differs from the captured panic".into());
                }
                Ok(Absolute {
                    game: restore(
                        h,
                        base,
                        policy::fields(&s, policy.save)?,
                        &policy::fields(&self.start.settings, policy.settings)?,
                    )?,
                    base,
                    policy,
                })
            },
        )?;
        Ok((absolute.game, report))
    }
}

fn bounded_state(value: &Value) -> Result<(), String> {
    fn walk(v: &Value, depth: u8, left: &mut usize) -> Option<()> {
        if depth > 32 {
            return None;
        }
        *left = left.checked_sub(1)?;
        match v {
            Value::Array(a) => {
                for entry in a {
                    walk(entry, depth + 1, left)?;
                }
            }
            Value::Object(m) => {
                for (k, v) in m {
                    *left = left.checked_sub(k.len())?;
                    walk(v, depth + 1, left)?;
                }
            }
            Value::String(s) => *left = left.checked_sub(s.len())?,
            _ => {}
        }
        Some(())
    }
    walk(value, 0, &mut (128 << 10))
        .ok_or_else(|| "canonical replay state exceeds the crash digest budget".into())
}
/// Inspect a session under the selected project's crashes directory using its debugger ID.
pub fn inspect_project(root: &Path, id: &str) -> Result<Value, String> {
    if !is_valid_comment_id(id) {
        return Err("expected a DBG session ID".into());
    }
    let dir = root.join("crashes");
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err("project has no local crash directory".into());
    }
    Ok(CrashBundle::open(&dir.join(id))?.inspect())
}

/// List completed local captures by debugger ID. Incomplete, active and non-session data
/// remain private. The bounded scan never follows links to another project's reports.
pub fn list_project(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join("crashes");
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(m) if m.is_dir() => (),
        _ => return Err("invalid project crash directory".into()),
    }
    let mut ids = Vec::new();
    for (i, entry) in fs::read_dir(dir).map_err(|e| e.to_string())?.enumerate() {
        if i >= 128 {
            return Err("too many entries in local crash directory".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .filter(|s| is_valid_comment_id(s))
            .map(str::to_owned)
        else {
            continue;
        };
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && fs::symlink_metadata(entry.path().join(MARKER)).is_ok_and(|m| m.is_file())
        {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}
