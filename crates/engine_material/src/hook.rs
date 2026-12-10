use crate::{MaterialDef, Stage};
const HOST: &str = include_str!("host.wgsl");
const ENTRIES: &str = r#"
@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> MaterialVertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var vertex: MaterialVertex;
    vertex.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    let size = vec2<f32>(textureDimensions(input_color));
    let local_uv = (uv * size - effect.rect.xy) / effect.rect.zw;
    vertex.source_uv = material_vertex(local_uv);
    return vertex;
}
@fragment
fn fs_material(in: MaterialVertex) -> @location(0) vec4<f32> {
    let p = vec2<i32>(floor(effect.rect.xy + in.source_uv * effect.rect.zw));
    return material_fragment(p, in.source_uv, source_pixel(p));
}
"#;
/// Complete shader and the position of the authored first line in it.
pub struct HookSource {
    pub wgsl: String,
    pub first_line: u32,
    pub source_lines: u32,
}
impl HookSource {
    pub fn authored_line(&self, line: u32) -> Option<u32> {
        let line = line.checked_sub(self.first_line)?;
        (line < self.source_lines).then_some(line + 1)
    }
}

impl MaterialDef {
    pub fn compose(&self, shader: &str) -> Result<HookSource, String> {
        if shader.len() > 256 * 1024 {
            return Err("material hook exceeds 256 KiB".into());
        }
        let surface = self.stage == Stage::Surface;
        let mut wgsl = String::from(if surface {
            include_str!("surface.wgsl")
        } else {
            HOST
        });
        wgsl.push_str(&self.shader_bindings()?);
        if !self.vertex_hook {
            wgsl.push_str("fn material_vertex(uv: vec2<f32>) -> vec2<f32> { return uv; }\n");
        }
        let first_line = wgsl.lines().count() as u32 + 1;
        wgsl.push_str(shader);
        wgsl.push('\n');
        wgsl.push_str(if surface {
            include_str!("surface_entries.wgsl")
        } else {
            ENTRIES
        });
        Ok(HookSource {
            wgsl,
            first_line,
            source_lines: shader.lines().count() as u32,
        })
    }
    #[cfg(feature = "compiler")]
    pub fn validate_hook(&self, shader: &str) -> Result<(), String> {
        self.check(shader, false)
    }
    #[cfg(feature = "compiler")]
    pub fn validate_webgl2_hook(&self, shader: &str) -> Result<(), String> {
        self.check(shader, true)
    }
    #[cfg(feature = "compiler")]
    fn check(&self, shader: &str, gl: bool) -> Result<(), String> {
        use naga::{
            ShaderStage,
            back::glsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        let source = self.compose(shader)?;
        let report = |at: Option<naga::SourceLocation>, text: String| {
            let line = at.and_then(|p| source.authored_line(p.line_number));
            match line {
                Some(n) => format!("{} ({}:{n}): {text}", self.id, self.shader),
                None => format!("{} ({}): {text}", self.id, self.shader),
            }
        };
        let module = naga::front::wgsl::parse_str(&source.wgsl)
            .map_err(|e| report(e.location(&source.wgsl), e.message().to_string()))?;
        if module.entry_points.len() != 2
            || module
                .global_variables
                .iter()
                .filter(|(_, v)| v.binding.is_some())
                .count()
                != 2 + usize::from(self.stage == Stage::Surface) + self.textures.len()
        {
            return Err(report(None,"declare textures and uniforms in the material definition; entry points belong to the host".into()));
        }
        let caps = if gl {
            Capabilities::empty()
        } else {
            Capabilities::default()
        };
        let info = Validator::new(ValidationFlags::all(), caps)
            .validate(&module)
            .map_err(|e| report(e.location(&source.wgsl), e.to_string()))?;
        if gl {
            let options = glsl::Options {
                version: glsl::Version::Embedded {
                    version: 300,
                    is_webgl: true,
                },
                ..Default::default()
            };
            for (stage, entry) in [
                (ShaderStage::Vertex, "vs_fullscreen"),
                (ShaderStage::Fragment, "fs_material"),
            ] {
                let pipeline = glsl::PipelineOptions {
                    shader_stage: stage,
                    entry_point: entry.into(),
                    multiview: None,
                };
                let mut output = String::new();
                glsl::Writer::new(
                    &mut output,
                    &module,
                    &info,
                    &options,
                    &pipeline,
                    Default::default(),
                )
                .and_then(|mut w| w.write())
                .map_err(|e| report(None, format!("{entry}: WebGL2 translation failed: {e}")))?;
            }
        }
        Ok(())
    }
}
