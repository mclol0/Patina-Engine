#![cfg(not(target_family = "wasm"))]
use std::{fs, process::Command};
#[test]
fn portable_file_import_export_and_inspection_match_the_golden_archive() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("bug report.sav");
    let exported = dir.path().join("export.sav");
    let slots = dir.path().join("slots");
    let bytes = include_bytes!("fixtures/town-v1.sav");
    fs::write(&fixture, bytes).unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        Command::new(env!("CARGO_BIN_EXE_patina-save"))
            .args(args)
            .output()
            .unwrap()
    };
    let imported = run(&[
        "import".as_ref(),
        slots.as_ref(),
        "town".as_ref(),
        fixture.as_ref(),
    ]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let summary: serde_json::Value = serde_json::from_slice(&imported.stdout).unwrap();
    assert_eq!(summary["thumbnail_size"], serde_json::json!([2, 1]));
    assert_eq!(run(&["list".as_ref(), slots.as_ref()]).stdout, b"town\n");
    assert!(
        run(&[
            "export".as_ref(),
            slots.as_ref(),
            "town".as_ref(),
            exported.as_ref()
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(&exported).unwrap(), bytes);
    assert_eq!(
        run(&["inspect".as_ref(), exported.as_ref()]).stdout,
        imported.stdout
    );
    fs::write(&exported, b"keep my file").unwrap();
    assert!(
        !run(&[
            "export".as_ref(),
            slots.as_ref(),
            "town".as_ref(),
            exported.as_ref()
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(&exported).unwrap(), b"keep my file");
}

#[test]
fn oversized_generations_leave_intact_progress_readable_and_preserve_compare_and_swap() {
    use engine_save::{
        Generation, LoadOutcome, MAX_SAVE_BYTES, Migrations, NativeSlots, SaveArchive, SaveError,
        SaveSlot, StorageBackend,
    };
    let dir = tempfile::tempdir().unwrap();
    let store = NativeSlots::open(dir.path()).unwrap();
    let slot = SaveSlot::new("con").unwrap();
    let valid = include_bytes!("fixtures/town-v1.sav");
    let archive = SaveArchive::decode(valid).unwrap();
    let migrations = Migrations::new("town.demo", 1);
    pollster::block_on(store.save(&slot, &Default::default(), &archive)).unwrap();
    let old = pollster::block_on(store.read(&slot)).unwrap();
    let primary = dir.path().join("slot-con.sav");
    let backup = dir.path().join("slot-con.bak");
    assert!(primary.is_file());
    for (generation, oversize, intact) in [
        (Generation::Primary, &primary, &backup),
        (Generation::Backup, &backup, &primary),
    ] {
        fs::write(intact, valid).unwrap();
        std::fs::File::create(oversize)
            .unwrap()
            .set_len(MAX_SAVE_BYTES + 1)
            .unwrap();
        let observation = pollster::block_on(store.read(&slot)).unwrap();
        assert_eq!(observation.oversized[&generation], MAX_SAVE_BYTES + 1);
        assert_eq!(
            pollster::block_on(store.list()).unwrap().as_slice(),
            std::slice::from_ref(&slot)
        );
        let recovered = match observation.load(&migrations).unwrap() {
            LoadOutcome::Primary(a) => {
                assert_eq!(generation, Generation::Backup);
                a
            }
            LoadOutcome::Recovered {
                archive,
                primary_error:
                    SaveError::OversizedGeneration {
                        generation: Generation::Primary,
                        ..
                    },
            } => archive,
            _ => panic!("lost the intact generation"),
        };
        assert_eq!(recovered, archive);
        assert!(matches!(
            pollster::block_on(store.save(&slot, &observation, &recovered)),
            Err(SaveError::OversizedGeneration { .. })
        ));
        assert!(matches!(
            pollster::block_on(store.save(&slot, &old, &recovered)),
            Err(SaveError::Conflict)
        ));
        assert_eq!(fs::metadata(oversize).unwrap().len(), MAX_SAVE_BYTES + 1);
    }
    for id in ["prn", "aux", "nul", "com1", "com9", "lpt1", "lpt9"] {
        let slot = SaveSlot::new(id).unwrap();
        pollster::block_on(store.save(&slot, &Default::default(), &archive)).unwrap();
        assert!(dir.path().join(format!("slot-{id}.sav")).is_file());
    }
}
