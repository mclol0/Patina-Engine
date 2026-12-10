//! Local stdio host for project-defined scene components. Register game descriptors in the same
//! `ComponentRegistry` as Studio, then pass that registry to `serve_scene`.
#![forbid(unsafe_code)]
#![cfg(not(target_family = "wasm"))]

mod protocol;
mod schema;
mod session;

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
    let session = session::Session::open(project, scene, writable, registry)?;
    protocol::serve(session, input, output)?;
    Ok(())
}
