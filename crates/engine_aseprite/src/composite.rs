//! Compose straight RGBA while retaining the document's original indexed/gray cel bytes.
//! File flags determine whether groups blend as isolated images or act as folders.
use crate::{
    CelData, Error, Frame, Layer, LayerKind, PaletteEntry, PixelFormat, Result, SpriteFile, Tileset,
};
#[path = "blend.rs"]
mod blend;

use std::collections::BTreeMap;

const MAX_SCRATCH_BYTES: usize = 64 * 1024 * 1024;
const MAX_PIXEL_WORK: u64 = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

struct Plan {
    children: Vec<Vec<usize>>,
    visible: Vec<bool>,
    root: usize,
}

impl Plan {
    fn new(layers: &[Layer], include_hidden: bool, leaf: Option<usize>) -> Result<Self> {
        if leaf.is_some_and(|id| layers.get(id).is_none_or(|l| l.kind == LayerKind::Group)) {
            return Err(Error::new("solo layer must be an image or tilemap layer"));
        }
        if layers.len() > usize::from(u16::MAX) + 1 {
            return Err(Error::new("too many layers"));
        }
        let root = layers.len();
        let mut children = vec![Vec::new(); root + 1];
        let mut visible = Vec::with_capacity(root);
        let mut ancestors = vec![root];
        let mut selected = vec![leaf.is_none(); root + 1];
        for (i, layer) in layers.iter().enumerate() {
            let depth = usize::from(layer.depth);
            if depth > MAX_DEPTH || depth >= ancestors.len() {
                return Err(Error::new("invalid or excessively deep layer hierarchy"));
            }
            ancestors.truncate(depth + 1);
            let parent = ancestors[depth];
            children[parent].push(i);
            if leaf == Some(i) {
                for &index in &ancestors {
                    selected[index] = true;
                }
                selected[i] = true;
            }
            // Reference layers guide the editor; Aseprite's normal export hides them.
            visible.push(
                (include_hidden || layer.flags & 1 != 0)
                    && layer.flags & 64 == 0
                    && (parent == root || visible[parent]),
            );
            if layer.kind == LayerKind::Group {
                ancestors.push(i);
            }
        }
        for (show, picked) in visible.iter_mut().zip(selected) {
            *show &= picked;
        }
        Ok(Self {
            children,
            visible,
            root,
        })
    }
}
struct Budget {
    work: u64,
    canvas_bytes: usize,
}
impl Budget {
    fn charge(&mut self, pixels: u64) -> Result<()> {
        self.work = self
            .work
            .checked_sub(pixels)
            .ok_or_else(|| Error::new("frame composition exceeds the pixel work budget"))?;
        Ok(())
    }
    fn canvas(&mut self, level: usize) -> Result<Vec<u8>> {
        if self.canvas_bytes > MAX_SCRATCH_BYTES / level {
            return Err(Error::new(
                "frame composition exceeds the canvas memory budget",
            ));
        }
        self.charge((self.canvas_bytes / 4) as u64)?;
        Ok(vec![0; self.canvas_bytes])
    }
}

fn z_order(frame: &Frame, i: usize, order: usize) -> (i32, i16) {
    let z = frame.cels.get(&(i as u16)).map_or(0, |c| c.z);
    (order as i32 + i32::from(z), z)
}
impl Plan {
    fn ordered_children(&self, frame: &Frame, parent: usize) -> Vec<usize> {
        let mut items: Vec<_> = self.children[parent].iter().copied().enumerate().collect();
        items.sort_by_key(|&(order, i)| z_order(frame, i, order));
        items.into_iter().map(|(_, i)| i).collect()
    }
}
impl SpriteFile {
    /// Leaf layer indices from back to front at a specific frame, including cel Z offsets
    /// and isolated group ordering. Reference layers are always omitted.
    pub fn frame_paint_order(&self, frame: usize, include_hidden: bool) -> Result<Vec<usize>> {
        let frame = self
            .frames
            .get(frame)
            .ok_or_else(|| Error::new("frame index out of range"))?;
        let plan = Plan::new(&self.layers, include_hidden, None)?;
        if self.flags & 2 == 0 {
            let mut layers: Vec<_> = (0..self.layers.len())
                .filter(|&i| plan.visible[i] && self.layers[i].kind != LayerKind::Group)
                .collect();
            layers.sort_by_key(|&i| z_order(frame, i, i));
            return Ok(layers);
        }
        let mut leaves = Vec::new();
        let mut pending = plan.ordered_children(frame, plan.root);
        pending.reverse();
        while let Some(i) = pending.pop() {
            if !plan.visible[i] {
                continue;
            }
            if self.layers[i].kind == LayerKind::Group {
                if self.layers[i].opacity != 0 {
                    pending.extend(plan.ordered_children(frame, i).into_iter().rev());
                }
            } else {
                leaves.push(i);
            }
        }
        Ok(leaves)
    }

    /// Draws the requested animation frame into tightly packed straight-alpha RGBA8.
    /// Indexed and grayscale inputs retain layer opacity and blends when drawn into this
    /// RGBA destination, equivalent to converting the editor canvas to RGB before export.
    /// Bounds all canvas scratch space (64 MiB), pixel visits (64 Mi), and group depth (64).
    pub fn render_frame(&self, index: usize) -> Result<Vec<u8>> {
        self.render_frame_with(index, false, None)
    }

    /// Draws the merged frame or one original leaf, applying its parent groups. Enabling
    /// hidden layers covers the ordinary visibility flag; editor reference layers stay guides.
    pub fn render_frame_with(
        &self,
        index: usize,
        include_hidden: bool,
        leaf_layer: Option<usize>,
    ) -> Result<Vec<u8>> {
        let frame = self
            .frames
            .get(index)
            .ok_or_else(|| Error::new("frame index out of range"))?;
        self.render_frame_with_palette(index, include_hidden, leaf_layer, &frame.palette)
    }

    /// Draws with replacement indexed colours without changing any authored palette or cel.
    pub fn render_frame_with_palette(
        &self,
        index: usize,
        include_hidden: bool,
        leaf_layer: Option<usize>,
        palette: &[PaletteEntry],
    ) -> Result<Vec<u8>> {
        let frame = self
            .frames
            .get(index)
            .ok_or_else(|| Error::new("frame index out of range"))?;
        if self.width == 0 || self.height == 0 {
            return Err(Error::new("zero-size sprite canvas"));
        }
        let bytes = usize::from(self.width)
            .checked_mul(usize::from(self.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::new("canvas size overflow"))?;
        let mut budget = Budget {
            canvas_bytes: bytes,
            work: MAX_PIXEL_WORK,
        };
        let mut out = budget.canvas(1)?;
        let plan = Plan::new(&self.layers, include_hidden, leaf_layer)?;
        let mut painter = Painter {
            file: self,
            frame,
            palette,
            tilesets: self.tilesets.iter().map(|set| (set.id, set)).collect(),
            plan: &plan,
            budget: &mut budget,
        };
        if self.flags & 2 != 0 {
            painter.group(plan.root, &mut out, 1)?;
        } else {
            let mut layers: Vec<_> = (0..self.layers.len()).collect();
            layers.sort_by_key(|&i| z_order(frame, i, i));
            for i in layers {
                if plan.visible[i] && self.layers[i].kind != LayerKind::Group {
                    painter.paint(i, &mut out)?;
                }
            }
        }
        Ok(out)
    }
}
struct Painter<'a> {
    file: &'a SpriteFile,
    frame: &'a Frame,
    palette: &'a [PaletteEntry],
    tilesets: BTreeMap<u32, &'a Tileset>,
    plan: &'a Plan,
    budget: &'a mut Budget,
}
impl Painter<'_> {
    fn group(&mut self, parent: usize, out: &mut [u8], level: usize) -> Result<()> {
        for i in self.plan.ordered_children(self.frame, parent) {
            if !self.plan.visible[i] {
                continue;
            }
            let l = &self.file.layers[i];
            if l.kind != LayerKind::Group {
                self.paint(i, out)?;
                continue;
            }
            if l.blend > 18 {
                return Err(Error::new("unknown group blend mode"));
            }
            if l.opacity == 0 {
                continue;
            }
            let mut scratch = self.budget.canvas(level + 1)?;
            self.group(i, &mut scratch, level + 1)?;
            self.budget.charge((out.len() / 4) as u64)?;
            for (dest, src) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(scratch.as_chunks::<4>().0)
            {
                *dest = blend::compose(*dest, *src, l.opacity, l.blend);
            }
        }
        Ok(())
    }
    fn paint(&mut self, i: usize, out: &mut [u8]) -> Result<()> {
        let layer = &self.file.layers[i];
        let layer_id = i as u16;
        let Some(cel) = self.frame.cels.get(&layer_id) else {
            return Ok(());
        };
        if layer.blend > 18 {
            return Err(Error::new("unknown layer blend mode"));
        }
        let opacity = if self.file.flags & 1 != 0 {
            blend::opacity(layer.opacity, cel.opacity)
        } else {
            cel.opacity
        };
        if opacity == 0 {
            return Ok(());
        }
        // Link placement, Z and opacity belong to the current cel. Only image data
        // is inherited; palettes always belong to the displayed frame.
        let mut data = &cel.data;
        let mut steps = 0;
        while let CelData::Link(target) = data {
            self.budget.charge(1)?;
            steps += 1;
            if steps > self.file.frames.len() {
                return Err(Error::new("cyclic cel link"));
            }
            data = &self
                .file
                .frames
                .get(usize::from(*target))
                .and_then(|f| f.cels.get(&layer_id))
                .ok_or_else(|| Error::new("missing linked cel"))?
                .data;
        }
        let source = Source::new(self.file.format, &self.tilesets, layer, data)?;
        let [sw, sh] = source.size();
        let (ox, oy) = (i64::from(cel.x), i64::from(cel.y));
        let x0 = ox.max(0);
        let y0 = oy.max(0);
        let x1 = (ox + i64::from(sw)).min(i64::from(self.file.width));
        let y1 = (oy + i64::from(sh)).min(i64::from(self.file.height));
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        self.budget.charge(((x1 - x0) * (y1 - y0)) as u64)?;
        let canvas = out.as_chunks_mut::<4>().0;
        for y in y0..y1 {
            let row = (y as usize) * usize::from(self.file.width);
            for x in x0..x1 {
                let Some(raw) = source.pixel((x - ox) as u32, (y - oy) as u32)? else {
                    continue;
                };
                let rgba = match self.file.format {
                    PixelFormat::Rgba => [raw[0], raw[1], raw[2], raw[3]],
                    PixelFormat::Gray => [raw[0], raw[0], raw[0], raw[1]],
                    PixelFormat::Indexed => {
                        let index = raw[0];
                        if index == self.file.transparent_index && layer.flags & 8 == 0 {
                            continue;
                        }
                        self.palette
                            .get(usize::from(index))
                            .ok_or_else(|| {
                                Error::new("palette index outside current frame palette")
                            })?
                            .rgba
                    }
                };
                let dest = &mut canvas[row + x as usize];
                *dest = blend::compose(*dest, rgba, opacity, layer.blend);
            }
        }
        Ok(())
    }
}

enum Source<'a> {
    Image {
        bytes: &'a [u8],
        w: u16,
        h: u16,
        bpp: usize,
    },
    Map {
        cells: &'a [u8],
        map_w: u16,
        map_h: u16,
        tile: &'a Tileset,
        bytes: &'a [u8],
        bpp: usize,
        masks: [u32; 4],
    },
}
fn check_bytes(bytes: &[u8], pixels: u64, bpp: usize) -> Result<()> {
    if pixels.checked_mul(bpp as u64) != Some(bytes.len() as u64) {
        return Err(Error::new("pixel payload size mismatch"));
    }
    Ok(())
}
impl<'a> Source<'a> {
    fn new(
        format: PixelFormat,
        tilesets: &BTreeMap<u32, &'a Tileset>,
        layer: &Layer,
        data: &'a CelData,
    ) -> Result<Self> {
        let bpp = format.bytes_per_pixel();
        match (layer.kind, data) {
            (
                LayerKind::Image,
                CelData::Pixels {
                    width,
                    height,
                    bytes,
                },
            ) => {
                check_bytes(bytes, u64::from(*width) * u64::from(*height), bpp)?;
                Ok(Self::Image {
                    bytes,
                    w: *width,
                    h: *height,
                    bpp,
                })
            }
            (
                LayerKind::Tilemap(id),
                CelData::Tiles {
                    width,
                    height,
                    bits,
                    masks,
                    bytes: cells,
                },
            ) => {
                if *bits != 32
                    || masks[0] == 0
                    || masks
                        .iter()
                        .enumerate()
                        .any(|(i, &a)| masks[i + 1..].iter().any(|b| a & b != 0))
                {
                    return Err(Error::new("invalid tile value width or masks"));
                }
                let tile = tilesets
                    .get(&id)
                    .copied()
                    .ok_or_else(|| Error::new("missing tileset ID"))?;
                let bytes = tile.pixels.as_deref().ok_or_else(|| {
                    Error::new(format!(
                        "tileset {} needs resolved external pixels",
                        tile.name
                    ))
                })?;
                if tile.width == 0 || tile.height == 0 {
                    return Err(Error::new("zero-size tile"));
                }
                check_bytes(cells, u64::from(*width) * u64::from(*height), 4)?;
                check_bytes(
                    bytes,
                    u64::from(tile.width) * u64::from(tile.height) * u64::from(tile.count),
                    bpp,
                )?;
                Ok(Self::Map {
                    cells,
                    map_w: *width,
                    map_h: *height,
                    tile,
                    bytes,
                    bpp,
                    masks: *masks,
                })
            }
            _ => Err(Error::new("cel payload is incompatible with its layer")),
        }
    }
    fn size(&self) -> [u32; 2] {
        match self {
            Self::Image { w, h, .. } => [u32::from(*w), u32::from(*h)],
            Self::Map {
                map_w, map_h, tile, ..
            } => [
                u32::from(*map_w) * u32::from(tile.width),
                u32::from(*map_h) * u32::from(tile.height),
            ],
        }
    }

    /// Called only inside the source rectangle. Payload sizes were checked by new.
    fn pixel(&self, x: u32, y: u32) -> Result<Option<&[u8]>> {
        let (bytes, pixel, bpp) = match self {
            Self::Image { w, bytes, bpp, .. } => {
                (*bytes, u64::from(y) * u64::from(*w) + u64::from(x), *bpp)
            }
            Self::Map {
                map_w,
                tile,
                bytes,
                cells,
                masks,
                bpp,
                ..
            } => {
                let (tw, th) = (u32::from(tile.width), u32::from(tile.height));
                let at = ((y / th) as usize * usize::from(*map_w) + (x / tw) as usize) * 4;
                let value =
                    u32::from_le_bytes(cells[at..at + 4].try_into().expect("validated tile width"));
                let id = (value & masks[0]) >> masks[0].trailing_zeros();
                if (tile.flags & 4 != 0 && id == 0) || (tile.flags & 4 == 0 && value == u32::MAX) {
                    return Ok(None);
                }
                if id >= tile.count {
                    return Err(Error::new("tile ID outside the tileset"));
                }
                let mut u = x % tw;
                let mut v = y % th;
                if value & masks[1] != 0 {
                    u = tw - 1 - u;
                }
                if value & masks[2] != 0 {
                    v = th - 1 - v;
                }
                if value & masks[3] != 0 {
                    std::mem::swap(&mut u, &mut v);
                    if u >= tw || v >= th {
                        return Ok(None);
                    }
                }
                (
                    *bytes,
                    (u64::from(id) * u64::from(th) + u64::from(v)) * u64::from(tw) + u64::from(u),
                    *bpp,
                )
            }
        };
        let at = (pixel * bpp as u64) as usize;
        Ok(Some(&bytes[at..at + bpp]))
    }
}
