#![forbid(unsafe_code)]

#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, io, path::PathBuf};
    let mut args = env::args_os().skip(1);
    let (mut stdio, mut write) = (false, false);
    let (mut project, mut scene) = (None, None);
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--stdio") => stdio = true,
            Some("--write") => write = true,
            Some("--project") => {
                project = Some(PathBuf::from(args.next().ok_or("missing --project path")?))
            }
            Some("--scene") => {
                scene = Some(PathBuf::from(args.next().ok_or("missing --scene path")?))
            }
            Some("--help" | "-h") => {
                println!("patina-mcp --stdio --project DIR --scene RELATIVE.scene.json [--write]");
                return Ok(());
            }
            _ => return Err(format!("unknown argument {flag:?}").into()),
        }
    }
    if !stdio {
        return Err("select --stdio transport".into());
    }
    let project = project.ok_or("--project DIR is required")?;
    let scene = scene.ok_or("--scene RELATIVE.scene.json is required")?;
    engine_mcp::serve_scene(
        &project,
        &scene,
        write,
        engine_scene::ComponentRegistry::with_engine_defaults(),
        io::stdin().lock(),
        io::stdout().lock(),
    )
}

// The stdio host is a desktop tool. The workspace also checks all targets on wasm.
#[cfg(target_family = "wasm")]
fn main() {}
