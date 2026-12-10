//! Import authored native Aseprite cells, layer offsets and embedded tilesets into a chunked
//! Patina tilemap. The source document's palette for the requested frame determines the atlas.
use crate::{
    Layer, LayerDef, LayerKind, LdtkProject, LdtkWorld, Level, TileInstance, Tilemap,
    TilemapConfig, Tileset,
};
use engine_aseprite::{
    CelData, LayerKind as SourceLayer, PixelFormat, SpriteFile, Tileset as SourceSet,
    import::layer_identities,
};
use engine_assets::{AssetServer, ImageAsset};
use glam::{IVec2, UVec2};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
const MAX_BYTES: u64 = 64 << 20;
const MAX_CELLS: usize = 1 << 20;

/// Editor-inspectable layer/cell data and the lossless RGBA atlases it samples.
pub struct ImportedTilemap {
    pub project: LdtkProject,
    pub images: BTreeMap<i64, ImageAsset>,
}
impl ImportedTilemap {
    /// Bind the imported atlases to the normal chunked renderer. Source tile coordinates are
    /// native texels, so the import uses atlas_scale=1.
    pub fn into_tilemap(self, config: TilemapConfig, assets: &mut AssetServer) -> Tilemap {
        self.bind(config, assets, None)
    }
    pub(crate) fn bind(
        self,
        mut config: TilemapConfig,
        assets: &mut AssetServer,
        previous: Option<&Tilemap>,
    ) -> Tilemap {
        config.atlas_scale = 1;
        let mut map = Tilemap::new(Arc::new(self.project), config);
        for (id, image) in self.images {
            if let Some(handle) = previous.and_then(|map| map.tileset_image(id))
                && let Some(resident) = assets.get_mut(handle)
            {
                *resident = image;
                map.set_tileset_image(id, handle.clone());
                continue;
            }
            let handle = assets.insert(image);
            assets.release_when_unused(&handle);
            map.set_tileset_image(id, handle);
        }
        map
    }
}

/// Import the tile layers of one source frame. Blank cells stay empty, so chunk culling
/// and normal tile queries work without a full-canvas sprite. Different square tile sizes
/// can coexist in their authored layers. Pass the intended device's texture edge limit.
pub fn import(
    file: &SpriteFile,
    frame: usize,
    include_hidden: bool,
    max_texture_edge: u32,
) -> Result<ImportedTilemap, String> {
    let selected = file
        .frames
        .get(frame)
        .ok_or("tilemap frame outside document")?;
    if !(1..=16384).contains(&max_texture_edge) {
        return Err("texture edge must be between 1 and 16384".into());
    }
    let mut layers = vec![];
    let mut decoded_cells = 0usize;
    let mut link_budget = MAX_CELLS;
    let tilesets: BTreeMap<_, _> = file.tilesets.iter().map(|set| (set.id, set)).collect();
    let mut draw_order = vec![None; file.layers.len()];
    for (rank, i) in file
        .frame_paint_order(frame, include_hidden)
        .map_err(|e| e.to_string())?
        .into_iter()
        .enumerate()
    {
        draw_order[i] = Some(rank);
    }
    let mut sets = BTreeMap::new();
    let mut plans = BTreeMap::<i64, AtlasPlan>::new();
    let mut cells_by_layer = Vec::new();
    let ids = layer_identities(file).map_err(|e| e.to_string())?;
    let mut ancestors: Vec<&engine_aseprite::Layer> = vec![];
    for id in ids {
        let layer = &file.layers[id.index];
        ancestors.truncate(usize::from(layer.depth));
        if layer.kind == SourceLayer::Group {
            ancestors.push(layer);
            continue;
        }
        let SourceLayer::Tilemap(set_id) = layer.kind else {
            continue;
        };
        let Some(rank) = draw_order[id.index] else {
            continue;
        };
        let Some(cel) = selected.cels.get(&(id.index as u16)) else {
            continue;
        };
        if layer.blend != 0
            || (file.flags & 2 != 0 && ancestors.iter().any(|p| p.opacity != 255 || p.blend != 0))
        {
            return Err(format!(
                "editable tilemap layer {:?} uses a blend mode or isolated group opacity; use merged-frame import to retain the composited pixels",
                layer.name
            ));
        }
        let set = tilesets
            .get(&set_id)
            .copied()
            .ok_or("missing tile layer source tileset")?;
        if set.width == 0 || set.width != set.height {
            return Err(format!(
                "tileset {:?} uses {} × {} tiles; this editable tilemap requires square cells",
                set.name, set.width, set.height
            ));
        }
        let data = resolved(file, frame, id.index as u16, &mut link_budget)?;
        let CelData::Tiles {
            width,
            height,
            bits,
            masks,
            bytes,
        } = data
        else {
            return Err("tilemap cel has no tile values".into());
        };
        if *bits != 32
            || masks[0] == 0
            || masks
                .iter()
                .enumerate()
                .any(|(i, m)| masks[i + 1..].iter().any(|n| m & n != 0))
        {
            return Err("invalid tile word size or overlapping tile masks".into());
        }
        let count = usize::from(*width) * usize::from(*height);
        decoded_cells = decoded_cells
            .checked_add(count)
            .ok_or("tile cell count overflow")?;
        if decoded_cells > MAX_CELLS || count.checked_mul(4) != Some(bytes.len()) {
            return Err("tile grid exceeds one million cells or has an invalid length".into());
        }
        let side = u32::from(set.width);
        if u64::from(*width).max(u64::from(*height)) * u64::from(side) > i32::MAX as u64 {
            return Err("tile coordinates exceed the engine pixel range".into());
        }
        let background = file.format == PixelFormat::Indexed && layer.flags & 8 != 0;
        let uid = i64::from(set.id) + (i64::from(background) << 32);
        let plan = plans.entry(uid).or_insert_with(|| AtlasPlan {
            set,
            background,
            transposed: BTreeSet::new(),
        });
        let mut cells = Vec::new();
        for (n, word) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*word);
            let tile = (word & masks[0]) >> masks[0].trailing_zeros();
            if (set.flags & 4 != 0 && tile == 0) || (set.flags & 4 == 0 && word == u32::MAX) {
                continue;
            }
            if tile >= set.count || tile > i32::MAX as u32 {
                return Err("tile ID out of range for its embedded tileset".into());
            }
            let diagonal = word & masks[3] != 0;
            if diagonal {
                plan.transposed.insert(tile);
            }
            let n = n as u32;
            cells.push((
                TileInstance {
                    px: IVec2::new(
                        ((n % u32::from(*width)) * side) as i32,
                        ((n / u32::from(*width)) * side) as i32,
                    ),
                    src: UVec2::ZERO,
                    flip_x: word & masks[1] != 0,
                    flip_y: word & masks[2] != 0,
                    tile_id: tile as i32,
                    alpha: 1.,
                },
                diagonal,
            ));
        }
        let offset = IVec2::new(i32::from(cel.x), i32::from(cel.y));
        let opacity = f32::from(cel.opacity) / 255.
            * if file.flags & 1 != 0 {
                f32::from(layer.opacity) / 255.
            } else {
                1.
            };

        cells_by_layer.push((
            rank,
            Layer {
                identifier: layer.name.clone(),
                iid: id.key,
                layer_def_uid: id.index as i64,
                kind: LayerKind::Tiles,
                grid_size: side,
                size_cells: UVec2::new((*width).into(), (*height).into()),
                px_total_offset: offset,
                opacity,
                visible: true,
                tileset_uid: Some(uid),
                tileset_rel_path: None,
                tiles: vec![],
                int_grid: vec![],
                entities: vec![],
                origin: offset.as_vec2(),
            },
            cells,
        ));
    }
    if plans.is_empty() {
        return Err("frame contains no selected tilemap cels".into());
    }
    let mut images = BTreeMap::new();
    let mut transposed = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    for (uid, plan) in plans {
        let (tileset, image, extra) =
            atlas(file, frame, uid, plan, max_texture_edge, &mut remaining)?;
        transposed.insert(uid, extra);
        sets.insert(uid, tileset);
        images.insert(uid, image);
    }
    cells_by_layer.sort_by_key(|(z, _, _)| std::cmp::Reverse(*z));
    for (_, mut layer, cells) in cells_by_layer {
        let uid = layer.tileset_uid.unwrap();
        let set = &sets[&uid];
        layer.tiles = cells
            .into_iter()
            .map(|(mut t, d)| {
                let index = if d {
                    transposed[&uid][&(t.tile_id as u32)]
                } else {
                    t.tile_id as u32
                };
                t.src = UVec2::new(index % set.columns, index / set.columns) * set.tile_grid_size;
                t
            })
            .collect();
        layers.push(layer);
    }
    let layer_defs = layers
        .iter()
        .map(|l| LayerDef {
            uid: l.layer_def_uid,
            identifier: l.identifier.clone(),
            grid_size: l.grid_size,
            int_grid_values: vec![],
        })
        .collect();
    let level = Level {
        identifier: "Canvas".into(),
        iid: "canvas".into(),
        uid: 0,
        world_position: IVec2::ZERO,
        world_depth: 0,
        size: UVec2::new(file.width.into(), file.height.into()),
        bg_color: None,
        layers,
        fields: vec![],
        external_rel_path: None,
    };
    let project = LdtkProject {
        json_version: "Aseprite".into(),
        base_dir: String::new(),
        worlds: vec![LdtkWorld {
            identifier: "Canvas".into(),
            iid: "canvas".into(),
            levels: vec![level],
        }],
        tilesets: sets.into_values().collect(),
        layer_defs,
    };
    Ok(ImportedTilemap { project, images })
}
fn resolved<'a>(
    file: &'a SpriteFile,
    mut frame: usize,
    layer: u16,
    links: &mut usize,
) -> Result<&'a CelData, String> {
    for _ in 0..file.frames.len() {
        let data = &file
            .frames
            .get(frame)
            .and_then(|f| f.cels.get(&layer))
            .ok_or("missing linked tilemap cel")?
            .data;
        if let CelData::Link(next) = data {
            *links = links
                .checked_sub(1)
                .ok_or("tilemap exceeds the linked cel work budget")?;
            frame = usize::from(*next);
        } else {
            return Ok(data);
        }
    }
    Err("cyclic linked tilemap cel".into())
}
/// Extract every declared tileset as a tile palette, including sets with no placed cells.
/// Uses the selected frame palette and foreground transparency for indexed documents.
pub fn import_tilesets(
    file: &SpriteFile,
    frame: usize,
    max_texture_edge: u32,
) -> Result<Vec<(Tileset, ImageAsset)>, String> {
    if frame >= file.frames.len() {
        return Err("tile palette frame outside document".into());
    }
    if !(1..=16384).contains(&max_texture_edge) {
        return Err("texture edge must be between 1 and 16384".into());
    }
    let mut remaining = MAX_BYTES;
    let mut tilesets = Vec::with_capacity(file.tilesets.len());
    for set in &file.tilesets {
        if set.width == 0 || set.width != set.height {
            return Err(format!(
                "tileset {:?} uses {} × {} tiles; this editable tile palette requires square cells",
                set.name, set.width, set.height
            ));
        }
        let plan = AtlasPlan {
            set,
            background: false,
            transposed: BTreeSet::new(),
        };
        let (metadata, image, _) = atlas(
            file,
            frame,
            i64::from(set.id),
            plan,
            max_texture_edge,
            &mut remaining,
        )?;
        tilesets.push((metadata, image));
    }
    Ok(tilesets)
}
struct AtlasPlan<'a> {
    set: &'a SourceSet,
    background: bool,
    transposed: BTreeSet<u32>,
}
type Atlas = (Tileset, ImageAsset, BTreeMap<u32, u32>);
fn atlas(
    file: &SpriteFile,
    frame: usize,
    uid: i64,
    plan: AtlasPlan<'_>,
    edge: u32,
    remaining: &mut u64,
) -> Result<Atlas, String> {
    let set = plan.set;
    let side = u32::from(set.width);
    let raw = set.pixels.as_deref().ok_or_else(|| {
        format!(
            "tileset {:?} needs explicit project-relative external pixel resolution",
            set.name
        )
    })?;
    let bpp = file.format.bytes_per_pixel();
    let pixels = u64::from(set.count) * u64::from(side) * u64::from(side);
    if set.count == 0 || pixels.checked_mul(bpp as u64) != Some(raw.len() as u64) {
        return Err("invalid embedded tileset byte length".into());
    }
    let count = set
        .count
        .checked_add(plan.transposed.len() as u32)
        .ok_or("tile atlas ID overflow")?;
    let max_cols = edge / side;
    if u64::from(count) > u64::from(max_cols).pow(2) {
        return Err(format!(
            "tileset {:?} exceeds the {edge} pixel target texture limit",
            set.name
        ));
    }
    let cols = count.isqrt().max(1).max(count.div_ceil(max_cols));
    let dimensions = UVec2::new(cols, count.div_ceil(cols)) * side;
    let allocation = u64::from(dimensions.x) * u64::from(dimensions.y) * 4;
    *remaining = remaining
        .checked_sub(allocation)
        .ok_or("tile atlas exceeds the 64 MiB import budget")?;
    let mut image = ImageAsset::solid(dimensions.x, dimensions.y, [0; 4]);
    let extra: BTreeMap<_, _> = plan.transposed.into_iter().zip(set.count..).collect();
    for (src, at, transpose) in (0..set.count)
        .map(|i| (i, i, false))
        .chain(extra.iter().map(|(&src, &at)| (src, at, true)))
    {
        let ox = (at % cols) * side;
        let oy = (at / cols) * side;
        for y in 0..side {
            for x in 0..side {
                let (sx, sy) = if transpose { (y, x) } else { (x, y) };
                let start = (((src * side + sy) * side + sx) as usize) * bpp;
                let p = &raw[start..start + bpp];
                let rgba = match file.format {
                    PixelFormat::Rgba => [p[0], p[1], p[2], p[3]],
                    PixelFormat::Gray => [p[0], p[0], p[0], p[1]],
                    PixelFormat::Indexed if p[0] == file.transparent_index && !plan.background => {
                        [0; 4]
                    }
                    PixelFormat::Indexed => {
                        file.frames[frame]
                            .palette
                            .get(usize::from(p[0]))
                            .ok_or("tileset index outside frame palette")?
                            .rgba
                    }
                };
                let target = (((oy + y) * dimensions.x + ox + x) * 4) as usize;
                image.rgba8[target..target + 4].copy_from_slice(&rgba);
            }
        }
    }
    let custom_data = set
        .tile_user
        .iter()
        .filter_map(|(&id, u)| u.text.as_ref().map(|s| (id as i32, s.clone())))
        .collect();
    let ts = Tileset {
        uid,
        identifier: set.name.clone(),
        rel_path: None,
        tile_grid_size: side,
        spacing: 0,
        padding: 0,
        px_size: dimensions,
        columns: cols,
        custom_data,
        enum_tags: Default::default(),
        tags: vec![],
    };
    Ok((ts, image, extra))
}
