//! Local stdio host for project-defined scene components. Register game descriptors in the same
//! `ComponentRegistry` as Studio, then pass that registry to `serve_scene`.
#![forbid(unsafe_code)]
#![cfg(not(target_family = "wasm"))]

mod ai;
#[cfg(not(target_family = "wasm"))]
mod material;
mod navigation;
mod playtest;
mod progress;
mod protocol;
mod schema;
mod session;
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
