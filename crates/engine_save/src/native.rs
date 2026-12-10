//! Atomic file replacement with a durable previous generation. Perform native I/O on the game's
//! background worker when saving during a frame-sensitive section.
use crate::{Generation, MAX_SAVE_BYTES, SaveError, SaveSlot, SlotCopies, StorageBackend};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub struct NativeSlots {
    directory: PathBuf,
}
fn storage(e: io::Error) -> SaveError {
    SaveError::Storage(e.to_string())
}
fn read_file(path: &Path, kind: Generation, observed: &mut SlotCopies) -> Result<(), SaveError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(storage(e)),
    };
    let length = file.metadata().map_err(storage)?.len();
    if length > MAX_SAVE_BYTES {
        observed.oversized.insert(kind, length);
        return Ok(());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SAVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(storage)?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > MAX_SAVE_BYTES {
        observed.oversized.insert(kind, actual);
        return Ok(());
    }
    match kind {
        Generation::Primary => observed.primary = Some(bytes),
        Generation::Backup => observed.backup = Some(bytes),
    }
    Ok(())
}
impl NativeSlots {
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, SaveError> {
        fs::create_dir_all(&directory).map_err(storage)?;
        let directory = directory.as_ref().canonicalize().map_err(storage)?;
        Ok(Self { directory })
    }
    fn lock(&self, exclusive: bool) -> Result<File, SaveError> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("slots.lock"))
            .map_err(storage)?;
        if exclusive {
            file.lock()
        } else {
            file.lock_shared()
        }
        .map_err(storage)?;
        Ok(file)
    }
    fn path(&self, slot: &SaveSlot, extension: &str) -> PathBuf {
        self.directory
            .join(format!("slot-{}.{extension}", slot.as_str()))
    }
    fn read_unlocked(&self, slot: &SaveSlot) -> Result<SlotCopies, SaveError> {
        let mut copies = SlotCopies::default();
        read_file(&self.path(slot, "sav"), Generation::Primary, &mut copies)?;
        read_file(&self.path(slot, "bak"), Generation::Backup, &mut copies)?;
        Ok(copies)
    }
    fn replace(
        &self,
        path: &Path,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<(), SaveError> {
        // All slots use the same directory lock. A killed process may leave this one staging file,
        // which the next writer truncates. Readers only open the final slot and backup names.
        let pending = self.directory.join("slot.pending");
        let mut file = File::create(&pending).map_err(storage)?;
        write(&mut file).map_err(storage)?;
        file.sync_all().map_err(storage)?;
        drop(file);
        fs::rename(&pending, path).map_err(storage)?;
        #[cfg(unix)]
        File::open(&self.directory)
            .and_then(|f| f.sync_all())
            .map_err(storage)?;
        Ok(())
    }
    fn commit_with(
        &self,
        slot: &SaveSlot,
        observed: &SlotCopies,
        rotate: bool,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<(), SaveError> {
        observed.comparable()?;
        let _lock = self.lock(true)?;
        let current = self.read_unlocked(slot)?;
        if &current != observed {
            return Err(SaveError::Conflict);
        }
        if rotate && let Some(primary) = &current.primary {
            self.replace(&self.path(slot, "bak"), |f| f.write_all(primary))?;
        }
        self.replace(&self.path(slot, "sav"), write)
    }
}
impl StorageBackend for NativeSlots {
    async fn list(&self) -> Result<Vec<SaveSlot>, SaveError> {
        let _lock = self.lock(false)?;
        let mut slots = std::collections::BTreeSet::new();
        for entry in fs::read_dir(&self.directory).map_err(storage)? {
            let entry = entry.map_err(storage)?;
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|s| s.strip_prefix("slot-")) else {
                continue;
            };
            if let Some(id) = name
                .strip_suffix(".sav")
                .or_else(|| name.strip_suffix(".bak"))
                && let Ok(slot) = SaveSlot::new(id)
            {
                slots.insert(slot);
            }
        }
        Ok(slots.into_iter().collect())
    }
    async fn read(&self, slot: &SaveSlot) -> Result<SlotCopies, SaveError> {
        let _lock = self.lock(false)?;
        self.read_unlocked(slot)
    }
    async fn commit(
        &self,
        slot: &SaveSlot,
        observed: &SlotCopies,
        bytes: &[u8],
        rotate: bool,
    ) -> Result<(), SaveError> {
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_SAVE_BYTES {
            return Err(SaveError::Format("slot exceeds size limit".into()));
        }
        observed.comparable()?;
        if observed.primary.as_deref() == Some(bytes) {
            return if self.read(slot).await? == *observed {
                Ok(())
            } else {
                Err(SaveError::Conflict)
            };
        }
        self.commit_with(slot, observed, rotate, |f| f.write_all(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadOutcome, Migrations, SaveArchive};
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    const GOLDEN: &[u8] = include_bytes!("../tests/fixtures/town-v1.sav");
    #[test]
    fn interrupted_writer() {
        let Some(dir) = std::env::var_os("PATINA_TEST_SLOT_CRASH_DIR") else {
            return;
        };
        let store = NativeSlots::open(dir).unwrap();
        let slot = SaveSlot::new("town").unwrap();
        let observed = pollster::block_on(store.read(&slot)).unwrap();
        store
            .commit_with(&slot, &observed, true, |file| {
                file.write_all(&GOLDEN[..20])?;
                file.sync_all()?;
                println!("PATINA_STAGED_HALF");
                io::stdout().flush()?;
                let _ = io::stdin().lock().read_line(&mut String::new())?;
                Err(io::Error::other("incomplete write"))
            })
            .unwrap_err();
    }
    #[test]
    fn killing_a_writer_mid_write_preserves_the_previous_complete_slot() {
        let dir = tempfile::tempdir().unwrap();
        let slot = SaveSlot::new("town").unwrap();
        let store = NativeSlots::open(dir.path()).unwrap();
        let archive = SaveArchive::decode(GOLDEN).unwrap();
        pollster::block_on(store.save(&slot, &SlotCopies::default(), &archive)).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native::tests::interrupted_writer",
                "--nocapture",
            ])
            .env("PATINA_TEST_SLOT_CRASH_DIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.contains("PATINA_STAGED_HALF") {
                    let _ = tx.send(());
                    return;
                }
            }
        });
        let staged = rx.recv_timeout(std::time::Duration::from_secs(15));
        let _ = child.kill();
        child.wait().unwrap();
        reader.join().unwrap();
        staged.expect("child wrote half the pending file");
        let observed = pollster::block_on(store.read(&slot)).unwrap();
        assert_eq!(observed.primary.as_deref(), Some(GOLDEN));
        assert_eq!(observed.backup.as_deref(), Some(GOLDEN));
        let mut next = archive.clone();
        next.world.ticks += 1;
        pollster::block_on(store.save(&slot, &observed, &next)).unwrap();
        fs::write(store.path(&slot, "sav"), b"broken").unwrap();
        let damaged = pollster::block_on(store.read(&slot)).unwrap();
        assert!(
            matches!(damaged.load(&Migrations::new("town.demo",1)).unwrap(),LoadOutcome::Recovered{archive:restored,..} if restored==archive)
        );
        pollster::block_on(store.save(&slot, &damaged, &archive)).unwrap();
        assert_eq!(
            pollster::block_on(store.read(&slot))
                .unwrap()
                .backup
                .as_deref(),
            Some(GOLDEN)
        );
    }
}
