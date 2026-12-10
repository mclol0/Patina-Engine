//! Hooks for an application's Steam Remote Storage callbacks. Immutable content-addressed keys
//! let two offline machines upload divergent progress without overwriting either copy.
use engine_core::digest::sha256_hex;
use engine_save::{
    LoadOutcome, MAX_SAVE_BYTES, Migrations, SaveError, SaveSlot, SlotCopies, StorageBackend,
};
use std::cmp::Ordering;

/// Implement with the game's initialized Steamworks client. Bound reads before allocating a
/// platform buffer. No Valve runtime or credentials are needed by standalone Patina games.
pub trait RemoteFiles {
    fn read_file(&mut self, name: &str, max_bytes: u64) -> Result<Vec<u8>, String>;
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
}
fn key(slot: &SaveSlot, bytes: &[u8]) -> String {
    format!("patina-{}-{}.sav", slot.as_str(), sha256_hex(bytes))
}
fn parse_key(name: &str) -> Result<(SaveSlot, &str), SaveError> {
    let invalid = || SaveError::Format("invalid remote save object name".into());
    let (slot, digest) = name
        .strip_prefix("patina-")
        .and_then(|s| s.strip_suffix(".sav"))
        .and_then(|s| s.rsplit_once('-'))
        .ok_or_else(invalid)?;
    if digest.len() != 64 || !digest.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
        return Err(invalid());
    }
    Ok((SaveSlot::new(slot)?, digest))
}
/// Returns the remote filename for use with the game's Steam cloud file listing.
pub fn upload(
    slot: &SaveSlot,
    copies: &SlotCopies,
    migrations: &Migrations,
    remote: &mut impl RemoteFiles,
) -> Result<String, SaveError> {
    let bytes = match copies.load(migrations)? {
        LoadOutcome::Empty => return Err(SaveError::Format("cannot upload an empty slot".into())),
        LoadOutcome::Primary(_) => copies.primary.as_deref(),
        LoadOutcome::Recovered { .. } => copies.backup.as_deref(),
    }
    .expect("validated archive present");
    let name = key(slot, bytes);
    remote
        .write_file(&name, bytes)
        .map_err(SaveError::Storage)?;
    Ok(name)
}
#[derive(Debug, PartialEq, Eq)]
pub enum Download {
    Imported(SaveSlot),
    AlreadyPresent(SaveSlot),
    KeptBoth {
        remote_slot: SaveSlot,
        remote_time_relative_to_local: Ordering,
    },
}
/// Import a cloud object locally, preserving any divergent local progress under its original slot.
/// Repeating a download returns the same result file and never adds another conflict copy.
pub async fn download(
    name: &str,
    migrations: &Migrations,
    local: &impl StorageBackend,
    remote: &mut impl RemoteFiles,
) -> Result<Download, SaveError> {
    let (slot, digest) = parse_key(name)?;
    let bytes = remote
        .read_file(name, MAX_SAVE_BYTES)
        .map_err(SaveError::Storage)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_SAVE_BYTES {
        return Err(SaveError::Format(
            "remote archive exceeds size limit".into(),
        ));
    }
    if sha256_hex(&bytes) != digest {
        return Err(SaveError::Checksum);
    }
    let archive = migrations.load(&bytes)?;
    let incoming = archive.encode()?;
    let observed = local.read(&slot).await?;
    let local_time = match observed.load(migrations)? {
        LoadOutcome::Empty => {
            local.save(&slot, &observed, &archive).await?;
            return Ok(Download::Imported(slot));
        }
        LoadOutcome::Primary(a) | LoadOutcome::Recovered { archive: a, .. } => {
            if a.encode()? == incoming {
                return Ok(Download::AlreadyPresent(slot));
            }
            a.header.saved_unix_seconds
        }
    };
    // Bound the prefix to keep the portable slot ID within 64 ASCII bytes.
    let prefix = &slot.as_str()[..slot.as_str().len().min(43)];
    let fork = SaveSlot::new(format!("{prefix}-cloud-{}", &digest[..14]))?;
    let prior = local.read(&fork).await?;
    if prior.primary.as_deref() != Some(incoming.as_slice()) {
        if prior.primary.is_some() || prior.backup.is_some() {
            return Err(SaveError::Conflict);
        }
        local.save(&fork, &prior, &archive).await?;
    }
    Ok(Download::KeptBoth {
        remote_slot: fork,
        remote_time_relative_to_local: archive.header.saved_unix_seconds.cmp(&local_time),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_save::{NativeSlots, SaveArchive};
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct SteamCallbacks(BTreeMap<String, Vec<u8>>);
    impl RemoteFiles for SteamCallbacks {
        fn read_file(&mut self, name: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
            let bytes = self.0.get(name).ok_or("missing object")?;
            if u64::try_from(bytes.len()).unwrap() > max_bytes {
                return Err("too large".into());
            }
            Ok(bytes.clone())
        }
        fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.0.insert(name.into(), bytes.to_vec());
            Ok(())
        }
    }
    #[test]
    fn offline_branches_survive_upload_and_repeated_download() {
        pollster::block_on(async {
            let bytes = include_bytes!("../../engine_save/tests/fixtures/town-v1.sav");
            let mut a = SaveArchive::decode(bytes).unwrap();
            let migrations = Migrations::new("town.demo", 1);
            let slot = SaveSlot::new("town").unwrap();
            let copies = SlotCopies {
                primary: Some(bytes.to_vec()),
                backup: None,
                ..Default::default()
            };
            let mut remote = SteamCallbacks::default();
            let name = upload(&slot, &copies, &migrations, &mut remote).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let local = NativeSlots::open(dir.path()).unwrap();
            assert_eq!(
                download(&name, &migrations, &local, &mut remote)
                    .await
                    .unwrap(),
                Download::Imported(slot.clone())
            );
            assert_eq!(
                download(&name, &migrations, &local, &mut remote)
                    .await
                    .unwrap(),
                Download::AlreadyPresent(slot.clone())
            );
            a.world.ticks += 20;
            a.header.saved_unix_seconds += 1;
            local.save(&slot, &copies, &a).await.unwrap();
            let got = download(&name, &migrations, &local, &mut remote)
                .await
                .unwrap();
            assert!(matches!(
                &got,
                Download::KeptBoth {
                    remote_time_relative_to_local: Ordering::Less,
                    ..
                }
            ));
            assert_eq!(
                download(&name, &migrations, &local, &mut remote)
                    .await
                    .unwrap(),
                got
            );
            assert_eq!(local.list().await.unwrap().len(), 2);
            assert_eq!(
                local.read(&slot).await.unwrap().primary.unwrap(),
                a.encode().unwrap()
            );
            remote.0.get_mut(&name).unwrap()[32] ^= 1;
            assert!(matches!(
                download(&name, &migrations, &local, &mut remote).await,
                Err(SaveError::Checksum)
            ));
        });
    }
}
