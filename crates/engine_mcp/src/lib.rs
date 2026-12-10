//! Local stdio host for project-defined scene components. Register game descriptors in the same
//! `ComponentRegistry` as Studio, then pass that registry to `serve_scene`.
#![forbid(unsafe_code)]
#![cfg(not(target_family = "wasm"))]

mod accessibility;
mod ai;
mod animator;
mod material;
mod navigation;
mod playtest;
mod progress;
mod protocol;
mod schema;
mod session;
mod sprite;
mod timeline;

use engine_scene::ComponentRegistry;
use std::{
    error::Error,
    io::{BufRead, Write},
    path::Path,
};

/// Serve one owner-selected scene until the client closes its input. Each call owns its
/// history, permission grant and revision counter. A write session holds the project's writer lock.
pub fn serve_scene(
    project: &Path,
    scene: &Path,
    writable: bool,
    registry: ComponentRegistry,
    input: impl BufRead,
    output: impl Write,
) -> Result<(), Box<dyn Error>> {
    serve_with_permissions(
        project,
        scene,
        Permissions {
            write: writable,
            execute: false,
        },
        registry,
        input,
        output,
    )
}

/// Separate owner grants for persistent document edits and isolated registered test runs.
#[derive(Default, Clone, Copy)]
pub struct Permissions {
    pub write: bool,
    pub execute: bool,
}

pub fn serve_with_permissions(
    project: &Path,
    scene: &Path,
    permissions: Permissions,
    registry: ComponentRegistry,
    input: impl BufRead,
    output: impl Write,
) -> Result<(), Box<dyn Error>> {
    serve_documents(project, scene, None, permissions, registry, input, output)
}

/// Optionally open an exported progress archive beside the scene. Each document has its own
/// revision and uses the same UndoStack implementation as the Studio brush and Inspector.
pub fn serve_documents(
    project: &Path,
    scene: &Path,
    archive: Option<&Path>,
    permissions: Permissions,
    registry: ComponentRegistry,
    input: impl BufRead,
    output: impl Write,
) -> Result<(), Box<dyn Error>> {
    let mut session = session::Session::open(project, scene, permissions, registry)?;
    session.archive = archive
        .map(|relative| progress::ArchiveSession::open(project, relative))
        .transpose()?;
    protocol::serve(session, input, output)?;
    Ok(())
}

/// Run a JSON array of the same named MCP tool calls from a shell or build script.
/// Each operation has its normal history and persistence semantics in one session.
pub fn run_batch(
    project: &Path,
    scene: &Path,
    permissions: Permissions,
    input: impl std::io::Read,
    mut out: impl Write,
) -> Result<(), Box<dyn Error>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Call {
        name: String,
        arguments: serde_json::Value,
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut input.take((1 << 20) + 1), &mut bytes)?;
    if bytes.len() > 1 << 20 {
        return Err("command file exceeds 1 MiB".into());
    }
    let calls: Vec<Call> = serde_json::from_slice(&bytes)?;
    if calls.is_empty() || calls.len() > 256 {
        return Err("provide 1..256 tool calls".into());
    }
    let mut session = session::Session::open(
        project,
        scene,
        permissions,
        ComponentRegistry::with_engine_defaults(),
    )?;
    let tools = schema::tools();
    let mut results = Vec::new();
    for (i, call) in calls.into_iter().enumerate() {
        let tool = tools
            .iter()
            .find(|t| t.name == call.name)
            .ok_or_else(|| format!("unknown tool {}", call.name))?;
        results.push(
            session
                .call(tool.name, tool.access, call.arguments)
                .map_err(|e| format!("command {} ({}): {e}", i + 1, tool.name))?,
        );
    }
    serde_json::to_writer(&mut out, &results)?;
    writeln!(&mut out)?;
    Ok(())
}
