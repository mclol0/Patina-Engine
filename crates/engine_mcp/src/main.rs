#![forbid(unsafe_code)]

#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, io, path::PathBuf};
    let mut args = env::args_os().skip(1);
    let mut batch = false;
    let (mut stdio, mut write, mut execute) = (false, false, false);
    let (mut project, mut scene, mut archive) = (None, None, None);
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--stdio") => stdio = true,
            Some("--batch") => batch = true,
            Some("--execute") => execute = true,
            Some("--write") => write = true,
            Some("--project") => {
                project = Some(PathBuf::from(args.next().ok_or("missing --project path")?))
            }
            Some("--save-archive") => {
                archive = Some(PathBuf::from(
                    args.next().ok_or("missing --save-archive path")?,
                ))
            }
            Some("--scene") => {
                scene = Some(PathBuf::from(args.next().ok_or("missing --scene path")?))
            }
            Some("--help" | "-h") => {
                println!(
                    "patina-mcp (--stdio | --batch) --project DIR --scene RELATIVE.scene.json [--write] [--execute] [--save-archive RELATIVE.sav]"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {flag:?}").into()),
        }
    }
    if stdio == batch {
        return Err("select --stdio or --batch".into());
    }
    let project = project.ok_or("--project DIR is required")?;
    let scene = scene.ok_or("--scene RELATIVE.scene.json is required")?;
    if batch {
        if archive.is_some() {
            return Err("save archives require --stdio".into());
        }
        return engine_mcp::run_batch(
            &project,
            &scene,
            engine_mcp::Permissions { write, execute },
            io::stdin().lock(),
            io::stdout().lock(),
        );
    }
    engine_mcp::serve_documents(
        &project,
        &scene,
        archive.as_deref(),
        engine_mcp::Permissions { write, execute },
        engine_scene::ComponentRegistry::with_engine_defaults(),
        io::stdin().lock(),
        io::stdout().lock(),
    )
}

// The stdio host is a desktop tool. The workspace also checks all targets on wasm.
#[cfg(target_family = "wasm")]
fn main() {}
