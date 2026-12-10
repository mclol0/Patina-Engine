//! Inspect, export or import portable progress files on desktop.
#![forbid(unsafe_code)]
#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use engine_save::{MAX_SAVE_BYTES, NativeSlots, SaveArchive, SaveSlot, StorageBackend};
    use std::{
        ffi::OsString,
        fs::File,
        io::{Read, Write},
        path::Path,
    };
    const HELP: &str = "patina-save inspect FILE\npatina-save list SLOT_DIRECTORY\npatina-save import SLOT_DIRECTORY SLOT FILE\npatina-save export SLOT_DIRECTORY SLOT NEW_FILE [--backup]";
    fn read(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_SAVE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    fn slot(name: &OsString) -> Result<SaveSlot, Box<dyn std::error::Error>> {
        Ok(SaveSlot::new(name.to_str().ok_or("slot must be UTF-8")?)?)
    }
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [command] if command == "--help" || command == "-h" => println!("{HELP}"),
        [command, file] if command == "inspect" => {
            let archive = SaveArchive::decode(&read(Path::new(file))?)?;
            println!("{}", archive.summary()?);
        }
        [command, dir] if command == "list" => {
            for id in pollster::block_on(NativeSlots::open(dir)?.list())? {
                println!("{}", id.as_str());
            }
        }
        [command, dir, id, input] if command == "import" => {
            let archive = SaveArchive::decode(&read(Path::new(input))?)?;
            let store = NativeSlots::open(dir)?;
            let id = slot(id)?;
            let observed = pollster::block_on(store.read(&id))?;
            pollster::block_on(store.save(&id, &observed, &archive))?;
            println!("{}", archive.summary()?);
        }
        [command, dir, id, output, ..]
            if command == "export"
                && (args.len() == 4 || args.len() == 5 && args[4] == "--backup") =>
        {
            let store = NativeSlots::open(dir)?;
            let copies = pollster::block_on(store.read(&slot(id)?))?;
            let selected = if args.len() == 5 {
                copies.backup
            } else {
                copies.primary
            };
            let bytes = selected.ok_or("requested save generation does not exist")?;
            SaveArchive::decode(&bytes)?;
            // Exports are new files. Finish and sync a sibling before publishing the name.
            let parent = Path::new(output)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(output)?;
            #[cfg(unix)]
            File::open(parent)?.sync_all()?;
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}
#[cfg(target_family = "wasm")]
fn main() {}
