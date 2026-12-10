use engine_save::{LoadOutcome, Migrations, SaveArchive, SaveError, SaveSlot, SlotCopies};
use serde_json::json;
const GOLDEN: &[u8] = include_bytes!("fixtures/town-v1.sav");
#[test]
fn golden_bytes_and_replay_digest_survive_restore_and_migration() {
    let snapshot = SaveArchive::decode(GOLDEN).unwrap();
    assert_eq!(snapshot.world.ticks, 9_007_199_254_740_993);
    assert_eq!(
        snapshot.thumbnail.as_ref().unwrap().rgba8,
        [0, 0, 0, 255, 11, 42, 33, 255]
    );
    assert_eq!(snapshot.encode().unwrap(), GOLDEN);
    assert_eq!(
        snapshot.world.digest().unwrap(),
        "c2555464f42e715deaa8660dbe890b1713d9f17f15072e9baa26c590f51c370c"
    );
    assert_eq!(
        engine_core::digest::canonical_digest(serde_json::to_value(&snapshot.world).unwrap())
            .unwrap(),
        snapshot.world.digest().unwrap()
    );
    let mut migrations = Migrations::new("town.demo", 2);
    assert!(matches!(
        migrations.load(GOLDEN),
        Err(SaveError::MissingMigration(1))
    ));
    migrations
        .register(1, |world| {
            let coins = world
                .state
                .as_object_mut()
                .and_then(|map| map.remove("coins"))
                .ok_or("missing coins")?;
            world.state["inventory"] = json!({"coins":coins});
            Ok(())
        })
        .unwrap();
    let migrated = migrations.load(GOLDEN).unwrap();
    assert_eq!(migrated.header.schema_version, 2);
    assert_eq!(migrated.world.state["inventory"]["coins"], 7);
    let bytes = migrated.encode().unwrap();
    assert_eq!(migrations.load(&bytes).unwrap(), migrated);
    assert!(matches!(
        Migrations::new("town.demo", 1).load(&bytes),
        Err(SaveError::FutureSchema { .. })
    ));
    assert!(matches!(
        Migrations::new("other", 1).load(GOLDEN),
        Err(SaveError::WrongGame { .. })
    ));
}
#[test]
fn rejects_truncation_corruption_and_wide_lengths_before_allocation() {
    for i in 0..GOLDEN.len() {
        assert!(SaveArchive::decode(&GOLDEN[..i]).is_err());
    }
    for length in [(1_u64 << 32) - 1, 1_u64 << 32, (1_u64 << 32) + 1, u64::MAX] {
        let mut bytes = GOLDEN.to_vec();
        bytes[12..20].copy_from_slice(&length.to_le_bytes());
        assert!(matches!(
            SaveArchive::decode(&bytes),
            Err(SaveError::Format(_))
        ));
    }
    let mut bad = GOLDEN.to_vec();
    bad[27] ^= 1;
    assert!(matches!(
        SaveArchive::decode(&bad),
        Err(SaveError::Checksum)
    ));
    let copies = SlotCopies {
        primary: Some(bad),
        backup: Some(GOLDEN.to_vec()),
        ..Default::default()
    };
    assert!(matches!(
        copies.load(&Migrations::new("town.demo", 1)).unwrap(),
        LoadOutcome::Recovered {
            primary_error: SaveError::Checksum,
            ..
        }
    ));
    for id in ["../slot", "Hero", "slot/file", "", "é"] {
        assert!(SaveSlot::new(id).is_err());
    }
}
