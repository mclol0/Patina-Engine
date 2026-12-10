use super::{MaterialDef, MaterialLibrary};
use engine_assets::{Asset, AssetLoadState, AssetServer, Handle, ImageAsset};
use engine_core::{App, Entity, InheritedVisibility, Plugin, Stage, Visibility};
use std::collections::BTreeMap;

struct Definition(MaterialDef);
impl Asset for Definition {}
struct ShaderText(String);
impl Asset for ShaderText {}
pub(super) struct TrackedFile {
    definition: Handle<Definition>,
    revision: Option<u64>,
    id: Option<String>,
    shader: Option<Handle<ShaderText>>,
    textures: Vec<Handle<ImageAsset>>,
    observed: Vec<u64>,
    error: Option<String>,
}

/// Register after the asset plugin. Failed descriptor, texture and shader edits keep the
/// previous installed pass available while the file watcher waits for a correction.
pub struct MaterialPlugin;
impl Plugin for MaterialPlugin {
    fn build(&self, app: &mut App) {
        app.resources.get_or_insert_default::<MaterialLibrary>();
        app.add_system(Stage::PreUpdate, |world, resources| {
            let Some(mut library) = resources.remove::<MaterialLibrary>() else {
                return;
            };
            if let Some(server) = resources.get_mut::<AssetServer>() {
                let mut query = world.query::<(
                    Entity,
                    &super::MaterialInstance2d,
                    Option<&Visibility>,
                    Option<&InheritedVisibility>,
                )>();
                let mut active: Vec<_> = query
                    .iter()
                    .filter(|(_, instance, vis, inherited)| {
                        !instance.material.is_empty()
                            && vis.is_none_or(|v| v.visible)
                            && inherited.is_none_or(|v| v.0)
                    })
                    .collect();
                active.sort_by_key(|(entity, ..)| entity.to_bits().get());
                for (_, instance, ..) in &active {
                    let _ = library.load(server, &instance.material);
                }
                library.refresh(server);
                library.scene_passes.clear();
                for (_, instance, ..) in active {
                    let Some(id) = library
                        .files
                        .get(&instance.material)
                        .and_then(|file| file.id.as_ref())
                    else {
                        continue;
                    };
                    if let Ok((phase, pass)) = library.pass(id, &instance.overrides) {
                        library.scene_passes.entry(phase).or_insert(pass);
                    }
                }
            }
            resources.insert(library);
        });
    }
}

impl MaterialLibrary {
    pub fn load(&mut self, server: &mut AssetServer, path: &str) -> Result<(), String> {
        if !engine_material::logical_path(path) || !path.ends_with(".material.json") {
            return Err("expected a project-relative .material.json file".into());
        }
        self.files.entry(path.into()).or_insert_with(|| {
            let definition = server.load_with_decoder(path, None, |bytes, _, path| {
                let def: MaterialDef =
                    serde_json::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))?;
                def.validate().map_err(|e| format!("{path}: {e}"))?;
                Ok(Definition(def))
            });
            TrackedFile {
                definition,
                revision: None,
                id: None,
                shader: None,
                textures: Vec::new(),
                observed: Vec::new(),
                error: None,
            }
        });
        Ok(())
    }
    /// Asset decode errors can precede a valid material ID.
    pub fn file_error(&self, path: &str) -> Option<&str> {
        self.files.get(path).and_then(|f| f.error.as_deref())
    }
    pub fn refresh(&mut self, server: &mut AssetServer) {
        let mut files = std::mem::take(&mut self.files);
        let mut owners: BTreeMap<String, String> = files
            .iter()
            .filter_map(|(p, f)| Some((f.id.clone()?, p.clone())))
            .collect();
        for (path, file) in &mut files {
            let result = file.read(server).and_then(|source| {
                if let Some((def, shader, images, revisions)) = source {
                    if owners.get(&def.id).is_some_and(|owner| owner != path) {
                        return Err(format!("material ID {} is already in use", def.id));
                    }
                    let id = def.id.clone();
                    self.queue(def, shader, images)?;
                    owners.insert(id.clone(), path.clone());
                    file.id = Some(id);
                    file.observed = revisions;
                }
                Ok(())
            });
            match result {
                Ok(()) => file.error = None,
                Err(message) => {
                    if file.error.as_ref() != Some(&message) {
                        log::warn!("{path}: {message}");
                    }
                    file.error = Some(message);
                }
            }
        }
        self.files = files;
    }
}

fn loaded<T: Asset>(server: &AssetServer, h: &Handle<T>) -> Result<Option<u64>, String> {
    match server.state(h) {
        AssetLoadState::Failed(e) => Err(e),
        AssetLoadState::NotFound => Err("material dependency was evicted".into()),
        AssetLoadState::Loading => Ok(None),
        AssetLoadState::Loaded => Ok(server.revision(h)),
    }
}
type FileSource = (MaterialDef, String, Vec<ImageAsset>, Vec<u64>);
impl TrackedFile {
    fn read(&mut self, server: &mut AssetServer) -> Result<Option<FileSource>, String> {
        let Some(rev) = loaded(server, &self.definition)? else {
            return Ok(None);
        };
        if self.revision != Some(rev) {
            let def = &server
                .get(&self.definition)
                .ok_or("missing material definition")?
                .0;
            if self.id.as_ref().is_some_and(|id| *id != def.id) {
                return Err("an active material's stable ID changed".into());
            }
            let path = def.shader.clone();
            let images = def.textures.clone();
            self.shader = Some(server.load_with_decoder(&path, None, |bytes, _, p| {
                String::from_utf8(bytes)
                    .map(ShaderText)
                    .map_err(|e| format!("{p}: {e}"))
            }));
            self.textures = images.iter().map(|i| server.load_image(&i.path)).collect();
            self.revision = Some(rev);
        }
        let shader = self.shader.as_ref().ok_or("missing shader handle")?;
        let Some(shader_rev) = loaded(server, shader)? else {
            return Ok(None);
        };
        let mut revisions = vec![rev, shader_rev];
        for image in &self.textures {
            let Some(r) = loaded(server, image)? else {
                return Ok(None);
            };
            revisions.push(r);
        }
        if self.observed == revisions {
            return Ok(None);
        }
        let def = server
            .get(&self.definition)
            .ok_or("missing material definition")?
            .0
            .clone();
        let source = server.get(shader).ok_or("missing WGSL asset")?.0.clone();
        let images = self
            .textures
            .iter()
            .map(|h| server.get(h).cloned().ok_or("missing material image"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some((def, source, images, revisions)))
    }
}
