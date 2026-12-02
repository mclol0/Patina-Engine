//! Game-agnostic sample components, prefabs, tile palette definitions, and the
//! `"Meadowbrook Sample"` starter scene (`32 px` logical grid, `20 × 12` tiles matching
//! the `640 × 360` camera frame) for **Patina Studio** (`EDITOR_DESIGN.md` & `docs/studio-design/`).

use engine_core::{Entity, World};
use engine_scene::{
    ComponentDescriptor, ComponentRegistry, FieldKind, FieldSpec, PrefabDocument, PrefabRegistry,
    SceneDocument,
};
use glam::IVec2;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Visual and authoring metadata for one terrain/tile in Patina Studio's built-in Tile Palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TilePaletteEntry {
    /// Non-zero tile ID stored inside `TileLayerDoc` (`0` = empty).
    pub id: i32,
    /// Human-readable terrain/tile label.
    pub name: &'static str,
    /// Suggested target layer (`"Ground"`, `"Decor"`, or `"Collision"`).
    pub layer_hint: &'static str,
    /// Primary sRGB colour `[R, G, B, A]`.
    pub primary_rgba: [u8; 4],
    /// Secondary detail sRGB colour `[R, G, B, A]`.
    pub accent_rgba: [u8; 4],
    /// Number key (`1`–`8`) for quick selection.
    pub shortcut_digit: u8,
}

/// Built-in 8-tile starter palette used by the Tile Palette panel and `wgpu` viewport atlas.
pub static STUDIO_TILE_PALETTE: &[TilePaletteEntry] = &[
    TilePaletteEntry {
        id: 1,
        name: "Meadow Grass",
        layer_hint: "Ground",
        primary_rgba: [158, 214, 98, 255],
        accent_rgba: [132, 194, 78, 255],
        shortcut_digit: 1,
    },
    TilePaletteEntry {
        id: 2,
        name: "Tall Grass",
        layer_hint: "Decor",
        primary_rgba: [52, 126, 68, 255],
        accent_rgba: [82, 168, 98, 255],
        shortcut_digit: 2,
    },
    TilePaletteEntry {
        id: 3,
        name: "Dirt Path",
        layer_hint: "Ground",
        primary_rgba: [222, 190, 146, 255],
        accent_rgba: [188, 154, 112, 255],
        shortcut_digit: 3,
    },
    TilePaletteEntry {
        id: 4,
        name: "Sandy Shore",
        layer_hint: "Ground",
        primary_rgba: [232, 212, 152, 255],
        accent_rgba: [204, 182, 122, 255],
        shortcut_digit: 4,
    },
    TilePaletteEntry {
        id: 5,
        name: "Clear Water",
        layer_hint: "Ground",
        primary_rgba: [64, 146, 214, 255],
        accent_rgba: [118, 192, 242, 255],
        shortcut_digit: 5,
    },
    TilePaletteEntry {
        id: 6,
        name: "Wildflowers",
        layer_hint: "Decor",
        primary_rgba: [142, 204, 92, 255],
        accent_rgba: [246, 206, 84, 255],
        shortcut_digit: 6,
    },
    TilePaletteEntry {
        id: 7,
        name: "Timber Floor",
        layer_hint: "Ground",
        primary_rgba: [158, 112, 74, 255],
        accent_rgba: [122, 84, 52, 255],
        shortcut_digit: 7,
    },
    TilePaletteEntry {
        id: 8,
        name: "Collision Wall",
        layer_hint: "Collision",
        primary_rgba: [108, 127, 147, 255],
        accent_rgba: [148, 166, 186, 255],
        shortcut_digit: 8,
    },
];

/// Looks up a `TilePaletteEntry` by `tile_id`.
pub fn palette_entry(tile_id: i32) -> Option<&'static TilePaletteEntry> {
    STUDIO_TILE_PALETTE.iter().find(|e| e.id == tile_id)
}

// ---------------- Sample Runtime Components ----------------

/// Sample NPC component (`"sample.npc"`) for testing Inspector edits and Play-In-Editor AI patrol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleNpc {
    /// Name displayed above the NPC and in speech greetings.
    pub display_name: String,
    /// Movement speed in tiles per second (`0.0..=12.0`).
    pub walk_speed: f32,
    /// Patrol pattern (`"idle"`, `"loop"`, `"ping_pong"`).
    pub patrol_mode: String,
    /// Horizontal patrol distance in tiles (`1..=12`).
    pub patrol_span_tiles: i32,
    /// Greeting line shown when the player approaches in Play mode.
    pub greeting: String,
}

impl Default for SampleNpc {
    fn default() -> Self {
        Self {
            display_name: "Villager".to_owned(),
            walk_speed: 2.0,
            patrol_mode: "ping_pong".to_owned(),
            patrol_span_tiles: 3,
            greeting: "Welcome to Meadowbrook! Edit my name or walk speed in the Inspector."
                .to_owned(),
        }
    }
}

/// Sample player spawn & Play-In-Editor controller component (`"sample.player_spawn"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSpawn {
    /// Spawn identifier (`"default"`, `"west_gate"`, etc.).
    pub spawn_tag: String,
    /// Player walk speed in tiles per second during Play-In-Editor (`0.5..=16.0`).
    pub move_speed: f32,
    /// Tunic/marker RGBA colour (`0.0..=1.0`).
    pub tint: [f32; 4],
}

impl Default for PlayerSpawn {
    fn default() -> Self {
        Self {
            spawn_tag: "default".to_owned(),
            move_speed: 4.5,
            tint: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

/// Sample scenery / prop / trigger component (`"sample.prop"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleProp {
    /// Visual archetype rendered in the viewport (`"oak_tree"`, `"cottage"`, `"signpost"`, `"boulder"`, `"waystone"`, `"portal_pad"`).
    pub sprite_kind: String,
    /// Whether this prop blocks player movement during Play-In-Editor.
    pub solid: bool,
    /// Optional sign/trigger caption.
    pub caption: String,
}

impl Default for SampleProp {
    fn default() -> Self {
        Self {
            sprite_kind: "oak_tree".to_owned(),
            solid: true,
            caption: String::new(),
        }
    }
}

// ---------------- FieldSpec Definitions ----------------

fn def_npc_name() -> Value {
    json!("Villager")
}
fn def_npc_speed() -> Value {
    json!(2.0)
}
fn def_npc_patrol() -> Value {
    json!("ping_pong")
}
fn def_npc_span() -> Value {
    json!(3)
}
fn def_npc_greeting() -> Value {
    json!("Welcome to Meadowbrook! Edit my name or walk speed in the Inspector.")
}

static SAMPLE_NPC_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "display_name",
        label: "Name",
        tooltip: "Character name shown above the NPC and in dialogue.",
        category: "Character",
        default_value: def_npc_name,
        step: None,
        hidden: false,
        kind: FieldKind::String,
    },
    FieldSpec {
        name: "walk_speed",
        label: "Walk speed",
        tooltip: "How many tiles this character walks each second (0.0 to 12.0 tiles/s).",
        category: "Movement",
        default_value: def_npc_speed,
        step: Some(0.25),
        hidden: false,
        kind: FieldKind::Float {
            min: Some(0.0),
            max: Some(12.0),
        },
    },
    FieldSpec {
        name: "patrol_mode",
        label: "Patrol pattern",
        tooltip: "Movement behavior used during Play-In-Editor.",
        category: "Movement",
        default_value: def_npc_patrol,
        step: None,
        hidden: false,
        kind: FieldKind::Enum(&["idle", "loop", "ping_pong"]),
    },
    FieldSpec {
        name: "patrol_span_tiles",
        label: "Patrol span (tiles)",
        tooltip: "Distance in tiles the character patrols from its origin.",
        category: "Movement",
        default_value: def_npc_span,
        step: Some(1.0),
        hidden: false,
        kind: FieldKind::Int {
            min: Some(1),
            max: Some(12),
        },
    },
    FieldSpec {
        name: "greeting",
        label: "Greeting",
        tooltip: "Dialogue line displayed when the player approaches in Play mode.",
        category: "Dialogue",
        default_value: def_npc_greeting,
        step: None,
        hidden: false,
        kind: FieldKind::Text,
    },
];

fn def_spawn_tag() -> Value {
    json!("default")
}
fn def_player_speed() -> Value {
    json!(4.5)
}
fn def_player_tint() -> Value {
    json!([1.0, 1.0, 1.0, 1.0])
}

static PLAYER_SPAWN_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "spawn_tag",
        label: "Spawn tag",
        tooltip: "Identifier matched when entering this scene from a portal.",
        category: "Spawn",
        default_value: def_spawn_tag,
        step: None,
        hidden: false,
        kind: FieldKind::String,
    },
    FieldSpec {
        name: "move_speed",
        label: "Move speed",
        tooltip: "Player movement speed in tiles/s during Play-In-Editor preview.",
        category: "Movement",
        default_value: def_player_speed,
        step: Some(0.5),
        hidden: false,
        kind: FieldKind::Float {
            min: Some(0.5),
            max: Some(16.0),
        },
    },
    FieldSpec {
        name: "tint",
        label: "Sprite tint",
        tooltip: "RGBA tint multiplier applied to the player sprite.",
        category: "Appearance",
        default_value: def_player_tint,
        step: None,
        hidden: false,
        kind: FieldKind::Color,
    },
];

fn def_prop_kind() -> Value {
    json!("oak_tree")
}
fn def_prop_solid() -> Value {
    json!(true)
}
fn def_prop_caption() -> Value {
    json!("")
}

static SAMPLE_PROP_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "sprite_kind",
        label: "Prop visual",
        tooltip: "Built-in starter visual used in the viewport.",
        category: "Appearance",
        default_value: def_prop_kind,
        step: None,
        hidden: false,
        kind: FieldKind::Enum(&[
            "oak_tree",
            "cottage",
            "signpost",
            "boulder",
            "waystone",
            "portal_pad",
        ]),
    },
    FieldSpec {
        name: "solid",
        label: "Blocks the player",
        tooltip: "Whether characters collide with this prop in Play mode.",
        category: "Collision",
        default_value: def_prop_solid,
        step: None,
        hidden: false,
        kind: FieldKind::Bool,
    },
    FieldSpec {
        name: "caption",
        label: "Sign / trigger text",
        tooltip: "Optional text shown when inspecting or stepping onto this object.",
        category: "Interaction",
        default_value: def_prop_caption,
        step: None,
        hidden: false,
        kind: FieldKind::String,
    },
];

/// Descriptor for `"sample.npc"`.
pub fn sample_npc_descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: "sample.npc",
        display_name: "Character",
        category: "Gameplay",
        fields: SAMPLE_NPC_FIELDS,
        default_json: || serde_json::to_value(SampleNpc::default()).unwrap_or_else(|_| json!({})),
        serialize_entity: |world: &World, entity: Entity| {
            let c = world.get::<&SampleNpc>(entity).ok()?;
            serde_json::to_value(&*c).ok()
        },
        apply_to_entity: |world: &mut World, entity: Entity, val: &Value| {
            let mut merged =
                serde_json::to_value(SampleNpc::default()).unwrap_or_else(|_| json!({}));
            merge_json(&mut merged, val);
            let parsed: SampleNpc = serde_json::from_value(merged).map_err(|e| e.to_string())?;
            let _ = world.insert_one(entity, parsed);
            Ok(())
        },
    }
}

/// Descriptor for `"sample.player_spawn"`.
pub fn player_spawn_descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: "sample.player_spawn",
        display_name: "Player Spawn",
        category: "Gameplay",
        fields: PLAYER_SPAWN_FIELDS,
        default_json: || serde_json::to_value(PlayerSpawn::default()).unwrap_or_else(|_| json!({})),
        serialize_entity: |world: &World, entity: Entity| {
            let c = world.get::<&PlayerSpawn>(entity).ok()?;
            serde_json::to_value(&*c).ok()
        },
        apply_to_entity: |world: &mut World, entity: Entity, val: &Value| {
            let mut merged =
                serde_json::to_value(PlayerSpawn::default()).unwrap_or_else(|_| json!({}));
            merge_json(&mut merged, val);
            let parsed: PlayerSpawn = serde_json::from_value(merged).map_err(|e| e.to_string())?;
            let _ = world.insert_one(entity, parsed);
            Ok(())
        },
    }
}

/// Descriptor for `"sample.prop"`.
pub fn sample_prop_descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: "sample.prop",
        display_name: "Scenery / Prop",
        category: "World",
        fields: SAMPLE_PROP_FIELDS,
        default_json: || serde_json::to_value(SampleProp::default()).unwrap_or_else(|_| json!({})),
        serialize_entity: |world: &World, entity: Entity| {
            let c = world.get::<&SampleProp>(entity).ok()?;
            serde_json::to_value(&*c).ok()
        },
        apply_to_entity: |world: &mut World, entity: Entity, val: &Value| {
            let mut merged =
                serde_json::to_value(SampleProp::default()).unwrap_or_else(|_| json!({}));
            merge_json(&mut merged, val);
            let parsed: SampleProp = serde_json::from_value(merged).map_err(|e| e.to_string())?;
            let _ = world.insert_one(entity, parsed);
            Ok(())
        },
    }
}

fn merge_json(dst: &mut Value, patch: &Value) {
    if let (Some(d), Some(p)) = (dst.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            d.insert(k.clone(), v.clone());
        }
    }
}

/// Registers Patina Studio's starter game-agnostic components and prefabs.
pub fn register_studio_sample_pack(registry: &mut ComponentRegistry, prefabs: &mut PrefabRegistry) {
    registry.register(sample_npc_descriptor());
    registry.register(player_spawn_descriptor());
    registry.register(sample_prop_descriptor());

    prefabs.register(
        PrefabDocument::new("player.spawn", "Player Spawn", "Gameplay")
            .with_component("engine.name", json!({ "value": "Player Spawn" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.player_spawn",
                serde_json::to_value(PlayerSpawn::default()).unwrap_or_else(|_| json!({})),
            ),
    );

    prefabs.register(
        PrefabDocument::new("npc.villager", "Town Villager", "Characters")
            .with_component("engine.name", json!({ "value": "Town Villager" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.npc",
                serde_json::to_value(SampleNpc::default()).unwrap_or_else(|_| json!({})),
            ),
    );

    prefabs.register(
        PrefabDocument::new("npc.ranger", "Guide", "Characters")
            .with_component("engine.name", json!({ "value": "Rowan" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.npc",
                json!({
                    "display_name": "Rowan",
                    "walk_speed": 2.0,
                    "patrol_mode": "idle",
                    "patrol_span_tiles": 2,
                    "greeting": "Welcome to Meadowbrook! The old bridge is east of here, past the tall grass."
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("prop.cottage", "Village Cottage", "Scenery")
            .with_component("engine.name", json!({ "value": "Village Cottage" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 1.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.prop",
                json!({
                    "sprite_kind": "cottage",
                    "solid": true,
                    "caption": ""
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("prop.oak_tree", "Meadow Tree", "Scenery")
            .with_component("engine.name", json!({ "value": "Meadow Tree" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 1.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.prop",
                json!({
                    "sprite_kind": "oak_tree",
                    "solid": true,
                    "caption": ""
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("prop.signpost", "Wooden Signpost", "Props")
            .with_component("engine.name", json!({ "value": "Signpost" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.5, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.prop",
                json!({
                    "sprite_kind": "signpost",
                    "solid": true,
                    "caption": "Meadowbrook Trail — East to Clearstream"
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("prop.waystone", "Milestone Waystone", "Props")
            .with_component("engine.name", json!({ "value": "Milestone Ledger" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.5, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.prop",
                json!({
                    "sprite_kind": "waystone",
                    "solid": true,
                    "caption": "Ledger stamped: zone witnessed."
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("trigger.portal", "Area Portal", "Triggers")
            .with_component("engine.name", json!({ "value": "East Gate" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.prop",
                json!({
                    "sprite_kind": "portal_pad",
                    "solid": false,
                    "caption": "Loads scenes/east_crossing.scene.json"
                }),
            ),
    );
}

/// Builds the ready-to-play `"Meadowbrook Sample"` starter scene (`32 px` logical grid, `20 × 12` tiles = `640 × 384 px`).
pub fn build_meadowbrook_sample_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> SceneDocument {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Meadowbrook Sample", 32);

    // 1. Paint 20×12 meadow clearing (-10..=9, -6..=5) with winding dirt path from Rowan's cottage east.
    if let Some(ground) = doc.layer_mut("Ground") {
        for y in -6..=5 {
            for x in -10..=9 {
                let on_cottage_walk = (-6..=-4).contains(&x) && (0..=4).contains(&y);
                let on_south_road = (-6..=9).contains(&x) && (3..=4).contains(&y);
                let tile = if on_cottage_walk || on_south_road {
                    3 // Dirt Path
                } else {
                    1 // Meadow Grass
                };
                ground.set_tile(IVec2::new(x, y), tile);
            }
        }
    }

    // 2. Paint rounded tall-grass patch in the northeast clearing + wildflower accents on Decor.
    if let Some(decor) = doc.layer_mut("Decor") {
        for y in -3..=1 {
            for x in 1..=7 {
                let corner = (x == 1 || x == 7) && (y == -3 || y == 1);
                if !corner {
                    decor.set_tile(IVec2::new(x, y), 2); // Tall Grass
                }
            }
        }
        for pos in [
            IVec2::new(-2, -1),
            IVec2::new(-1, 1),
            IVec2::new(-8, 2),
            IVec2::new(0, -4),
        ] {
            decor.set_tile(pos, 6); // Wildflowers
        }
    }

    // 3. Mark cottage footprint on Collision so Play mode respects building walls.
    if let Some(col) = doc.layer_mut("Collision") {
        for y in -3..=-1 {
            for x in -6..=-4 {
                col.set_tile(IVec2::new(x, y), 8);
            }
        }
    }

    // 4. Place starter entities using PlaceEntityCommand so every override is registry-validated.
    let mut place_cottage = PlaceEntityCommand::from_prefab("prop.cottage", [-160.0, -32.0]);
    let _ = place_cottage.apply(&mut doc, registry, prefabs);

    let mut place_ranger = PlaceEntityCommand::from_prefab("npc.ranger", [-160.0, 32.0]);
    let _ = place_ranger.apply(&mut doc, registry, prefabs);

    let mut place_spawn = PlaceEntityCommand::from_prefab("player.spawn", [64.0, 96.0]);
    let _ = place_spawn.apply(&mut doc, registry, prefabs);

    let mut place_sign = PlaceEntityCommand::from_prefab("prop.signpost", [-96.0, 64.0]);
    let _ = place_sign.apply(&mut doc, registry, prefabs);

    for pos in [
        [-256.0, -96.0],
        [-32.0, -128.0],
        [224.0, -128.0],
        [-224.0, 32.0],
        [256.0, 64.0],
        [-32.0, 160.0],
    ] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    let mut portal = PlaceEntityCommand::from_prefab("trigger.portal", [256.0, 96.0]);
    let _ = portal.apply(&mut doc, registry, prefabs);

    doc
}

/// Builds the ready-to-play `"Trial Courtyard"` creator template scene (`32 px` grid, `20 x 12` tiles)
/// pairing a `Trial Steward` NPC (`StewardTrial`) with a `Milestone Ledger` waystone (`MilestoneLedger`),
/// returning `(scene_doc, steward_entity_id, ledger_entity_id)`.
pub fn build_trial_courtyard_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Trial Courtyard", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for y in -6..=5 {
            for x in -10..=9 {
                let on_courtyard_plaza = (-5..=4).contains(&x) && (-2..=2).contains(&y);
                let on_approach_road = (-1..=0).contains(&x) && (2..=5).contains(&y);
                let on_pond = (6..=8).contains(&x) && (-4..=-2).contains(&y);
                let on_pond_shore = (5..=9).contains(&x) && (-5..=-1).contains(&y);
                let tile = if on_pond {
                    5 // Clear Water
                } else if on_courtyard_plaza {
                    7 // Timber / Courtyard Planks
                } else if on_approach_road {
                    3 // Dirt Path
                } else if on_pond_shore {
                    4 // Sandy Shore
                } else {
                    1 // Meadow Grass
                };
                ground.set_tile(IVec2::new(x, y), tile);
            }
        }
    }

    if let Some(decor) = doc.layer_mut("Decor") {
        for y in -4..=-2 {
            for x in -9..=-6 {
                decor.set_tile(IVec2::new(x, y), 2); // Tall Grass wild band
            }
        }
        for pos in [
            IVec2::new(-6, 1),
            IVec2::new(5, 1),
            IVec2::new(-3, 4),
            IVec2::new(2, 4),
        ] {
            decor.set_tile(pos, 6); // Wildflowers
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for y in -5..=-3 {
            for x in -2..=0 {
                col.set_tile(IVec2::new(x, y), 8);
            }
        }
    }

    let mut lodge = PlaceEntityCommand::from_prefab("prop.cottage", [-32.0, -96.0]);
    let _ = lodge.apply(&mut doc, registry, prefabs);
    if let Some(lodge_id) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&lodge_id)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Steward Lodge" }),
        );
    }

    let mut steward = PlaceEntityCommand::from_prefab("npc.ranger", [-32.0, -32.0]);
    let _ = steward.apply(&mut doc, registry, prefabs);
    let steward_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("steward placed");
    if let Some(rec) = doc.entities.get_mut(&steward_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Trial Steward" }),
        );
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Trial Steward",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Three of mine, three of yours. Begin?"
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/steward_trial.pscript" }),
        );
    }

    let mut ledger = PlaceEntityCommand::from_prefab("prop.waystone", [96.0, -32.0]);
    let _ = ledger.apply(&mut doc, registry, prefabs);
    let ledger_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("ledger placed");
    if let Some(rec) = doc.entities.get_mut(&ledger_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Milestone Ledger" }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/milestone_ledger.pscript" }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-32.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    let mut sign = PlaceEntityCommand::from_prefab("prop.signpost", [-128.0, 32.0]);
    let _ = sign.apply(&mut doc, registry, prefabs);
    if let Some(sign_id) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&sign_id)
    {
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Trial Courtyard - 3v3 fixed roster, 1x first-win reward."
            }),
        );
    }

    for pos in [
        [-256.0, 96.0],
        [224.0, 96.0],
        [-256.0, -160.0],
        [224.0, -160.0],
    ] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, steward_id, ledger_id)
}

/// Builds the ready-to-play `"Approach Road"` creator template scene (`32 px` grid, `20 x 12` tiles)
/// demonstrating `start -> mid landmark -> turn-back` with one trailhead rest NPC, an `ApproachAnchor`
/// steward, and a 3-click `ApproachSignpost` at the closed cliff steps (`0` diagnostics).
pub fn build_approach_road_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Approach Road", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for y in -6..=5 {
            for x in -10..=9 {
                let on_west_trail = (-9..=-2).contains(&x) && (1..=2).contains(&y);
                let on_mid_climb = (-3..=3).contains(&x) && (-1..=1).contains(&y);
                let on_rim_ledge = (2..=6).contains(&x) && (-2..=-1).contains(&y);
                let on_unopened_steps = (7..=9).contains(&x) && (-3..=0).contains(&y);
                let on_creek = (-4..=2).contains(&x) && (-5..=-4).contains(&y);
                let tile = if on_creek {
                    5 // Clear Water
                } else if on_unopened_steps {
                    7 // Worn Timber / Stone Treads (blocked by Collision at rim)
                } else if on_west_trail || on_mid_climb || on_rim_ledge {
                    3 // Dirt Path
                } else {
                    1 // Meadow Grass
                };
                ground.set_tile(IVec2::new(x, y), tile);
            }
        }
    }

    if let Some(decor) = doc.layer_mut("Decor") {
        for pos in [
            IVec2::new(-7, 0),
            IVec2::new(-1, 3),
            IVec2::new(4, 1),
            IVec2::new(1, -3),
        ] {
            decor.set_tile(pos, 6); // Wildflowers
        }
    }

    // Close the steps beyond x = 7 so the turn-back rim opens nothing!
    if let Some(col) = doc.layer_mut("Collision") {
        for y in -4..=1 {
            col.set_tile(IVec2::new(7, y), 8);
        }
        for y in -3..=-1 {
            for x in -8..=-6 {
                col.set_tile(IVec2::new(x, y), 8);
            }
        }
    }

    let mut waystation = PlaceEntityCommand::from_prefab("prop.cottage", [-224.0, -64.0]);
    let _ = waystation.apply(&mut doc, registry, prefabs);
    if let Some(wid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&wid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Waystation" }));
    }

    // Single rest point on the return road (§3 rule: one known rest point, no camp on the rim).
    let mut rest_npc = PlaceEntityCommand::from_prefab("npc.villager", [-224.0, 32.0]);
    let _ = rest_npc.apply(&mut doc, registry, prefabs);
    if let Some(rid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&rid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Rest Keeper" }));
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Rest Keeper",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Rest at the waystation, then walk the ridge road again."
            }),
        );
    }

    // Anchor NPC owning the seen-gated approach tease (`behaviors/approach_anchor.pscript`).
    let mut anchor = PlaceEntityCommand::from_prefab("npc.ranger", [-32.0, -32.0]);
    let _ = anchor.apply(&mut doc, registry, prefabs);
    let anchor_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("anchor placed");
    if let Some(rec) = doc.entities.get_mut(&anchor_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Approach Steward" }),
        );
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Approach Steward",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "The ridge path is open walking, and no farther yet."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/approach_anchor.pscript" }),
        );
    }

    // Mid-landmark stone marker along the climb.
    let mut mid_stone = PlaceEntityCommand::from_prefab("prop.waystone", [96.0, -32.0]);
    let _ = mid_stone.apply(&mut doc, registry, prefabs);
    if let Some(mid_id) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&mid_id)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Ridge Milestone" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": ""
            }),
        );
    }

    // Turn-back signpost at the foot of the closed steps (`behaviors/approach_signpost.pscript`).
    let mut sign = PlaceEntityCommand::from_prefab("prop.signpost", [192.0, -32.0]);
    let _ = sign.apply(&mut doc, registry, prefabs);
    let sign_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("sign placed");
    if let Some(rec) = doc.entities.get_mut(&sign_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Turn-Back Signpost" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Upper ridge: beyond, unopened."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/approach_signpost.pscript" }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-128.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-288.0, 128.0], [160.0, 96.0], [224.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, anchor_id, sign_id)
}

/// Builds the playable `"Supply Waystation"` creator template scene (`T-88` coin-checked
/// `SupplyCounter` + no-cost `RestWaystation`, `0` Keepkin/canon names, `Problems 0`).
pub fn build_supply_waystation_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Supply Waystation", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for gy in -6..=5 {
            for gx in -10..=9 {
                let pos = IVec2::new(gx, gy);
                let is_pond = (-8..=-5).contains(&gx) && (-5..=-3).contains(&gy);
                let is_road = ((-2..=1).contains(&gy) && (-9..=8).contains(&gx))
                    || ((-2..=2).contains(&gx) && (1..=4).contains(&gy));
                let tid = if is_pond {
                    5
                } else if is_road {
                    3
                } else {
                    1
                };
                ground.set_tile(pos, tid);
            }
        }
    }

    if let Some(decor) = doc.layer_mut("Decor") {
        for pos in [IVec2::new(-6, 3), IVec2::new(5, 3)] {
            decor.set_tile(pos, 6);
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for gy in -5..=-3 {
            for gx in -8..=-5 {
                col.set_tile(IVec2::new(gx, gy), 8);
            }
        }
    }

    let mut stall = PlaceEntityCommand::from_prefab("prop.cottage", [-64.0, -96.0]);
    let _ = stall.apply(&mut doc, registry, prefabs);
    if let Some(sid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&sid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Supply Stall" }));
    }

    let mut clerk = PlaceEntityCommand::from_prefab("npc.ranger", [-64.0, -32.0]);
    let _ = clerk.apply(&mut doc, registry, prefabs);
    let clerk_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("clerk placed");
    if let Some(rec) = doc.entities.get_mut(&clerk_id) {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Supply Clerk" }));
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Supply Clerk",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Counter open. Solo or bundle, coin checked first."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/supply_counter.pscript" }),
        );
    }

    let mut bench = PlaceEntityCommand::from_prefab("prop.waystone", [160.0, -96.0]);
    let _ = bench.apply(&mut doc, registry, prefabs);
    if let Some(bid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&bid)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Waystation Bench" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": ""
            }),
        );
    }

    let mut keeper = PlaceEntityCommand::from_prefab("npc.villager", [96.0, -32.0]);
    let _ = keeper.apply(&mut doc, registry, prefabs);
    let keeper_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("keeper placed");
    if let Some(rec) = doc.entities.get_mut(&keeper_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Waystation Keeper" }),
        );
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Waystation Keeper",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Rest here. No coin, no tally, just rest."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/rest_waystation.pscript" }),
        );
    }

    let mut sign = PlaceEntityCommand::from_prefab("prop.signpost", [-160.0, 32.0]);
    let _ = sign.apply(&mut doc, registry, prefabs);
    if let Some(sign_id) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&sign_id)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Counter Notice" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Supply Counter: coin checked first; free rest beside."
            }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-16.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-256.0, 128.0], [224.0, 128.0], [256.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, clerk_id, keeper_id)
}

/// Builds the playable `"Roster Gate"` safe-hub creator template scene (`T-93` `RosterGate`
/// ledger fixture + `RestWaystation` host service, `0` game-specific terms, `Problems 0`).
pub fn build_roster_gate_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Roster Gate", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for gy in -6..=5 {
            for gx in -10..=9 {
                let pos = IVec2::new(gx, gy);
                let in_courtyard = (-6..=6).contains(&gx) && (-3..=3).contains(&gy);
                let in_south_walk = (-1..=1).contains(&gx) && (3..=5).contains(&gy);
                let in_fountain = (-8..=-6).contains(&gx) && (-5..=-4).contains(&gy);
                let tid = if in_fountain {
                    5
                } else if in_courtyard || in_south_walk {
                    3
                } else {
                    1
                };
                ground.set_tile(pos, tid);
            }
        }
    }

    if let Some(decor) = doc.layer_mut("Decor") {
        for pos in [IVec2::new(-7, 2), IVec2::new(7, 2), IVec2::new(5, -4)] {
            decor.set_tile(pos, 6);
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for gy in -5..=-4 {
            for gx in -8..=-6 {
                col.set_tile(IVec2::new(gx, gy), 8);
            }
        }
    }

    let mut hall = PlaceEntityCommand::from_prefab("prop.cottage", [0.0, -128.0]);
    let _ = hall.apply(&mut doc, registry, prefabs);
    if let Some(hid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&hid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Depot Lodge" }));
    }

    // Stationary roster gate fixture (`behaviors/roster_gate.pscript`).
    let mut gate_fixture = PlaceEntityCommand::from_prefab("prop.waystone", [-64.0, -32.0]);
    let _ = gate_fixture.apply(&mut doc, registry, prefabs);
    let gate_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("roster gate placed");
    if let Some(rec) = doc.entities.get_mut(&gate_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Roster Ledger" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": "Roster Ledger: active squad left, reserve pages right."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/roster_gate.pscript" }),
        );
    }

    // Separate host rest service beside the gate (§4 rule: storage never heals; host service heals).
    let mut host = PlaceEntityCommand::from_prefab("npc.ranger", [96.0, -32.0]);
    let _ = host.apply(&mut doc, registry, prefabs);
    let host_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("bunk host placed");
    if let Some(rec) = doc.entities.get_mut(&host_id) {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Bunk Host" }));
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Bunk Host",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Rest here at the host desk; the ledger beside me holds reserves."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/rest_waystation.pscript" }),
        );
    }

    let mut notice = PlaceEntityCommand::from_prefab("prop.signpost", [-160.0, 32.0]);
    let _ = notice.apply(&mut doc, registry, prefabs);
    if let Some(nid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&nid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Hub Notice" }));
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Safe hub: swap squad units at the ledger; rest at the host."
            }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [0.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-256.0, 128.0], [224.0, 128.0], [256.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, gate_id, host_id)
}

/// Builds the playable `"Reconnect Digest"` creator template scene (`T-103` `ReconnectDigest`
/// notice board + safe-moment bench & village steward, `0` game-specific terms, `Problems 0`).
pub fn build_reconnect_digest_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Reconnect Digest", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for gy in -6..=5 {
            for gx in -10..=9 {
                let pos = IVec2::new(gx, gy);
                let in_square = (-5..=5).contains(&gx) && (-2..=3).contains(&gy);
                let in_east_path = (5..=9).contains(&gx) && (0..=1).contains(&gy);
                let in_pond = (-8..=-6).contains(&gx) && (-5..=-3).contains(&gy);
                let tid = if in_pond {
                    5
                } else if in_square || in_east_path {
                    3
                } else {
                    1
                };
                ground.set_tile(pos, tid);
            }
        }
    }

    if let Some(decor) = doc.layer_mut("Decor") {
        for pos in [IVec2::new(-6, 2), IVec2::new(6, 3), IVec2::new(4, -4)] {
            decor.set_tile(pos, 6);
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for gy in -5..=-3 {
            for gx in -8..=-6 {
                col.set_tile(IVec2::new(gx, gy), 8);
            }
        }
    }

    let mut hall = PlaceEntityCommand::from_prefab("prop.cottage", [-64.0, -128.0]);
    let _ = hall.apply(&mut doc, registry, prefabs);
    if let Some(hid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&hid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Square Hall" }));
    }

    // Reconnect Digest board owning `behaviors/reconnect_digest.pscript`.
    let mut board = PlaceEntityCommand::from_prefab("prop.signpost", [-32.0, -32.0]);
    let _ = board.apply(&mut doc, registry, prefabs);
    let board_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("digest board placed");
    if let Some(rec) = doc.entities.get_mut(&board_id) {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Digest Board" }));
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "While You Were Away: Needs You, Mentions, Progress, World, Resume."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/reconnect_digest.pscript" }),
        );
    }

    // Last-safe-moment bench (`resume_target`).
    let mut safe_bench = PlaceEntityCommand::from_prefab("prop.waystone", [96.0, -32.0]);
    let _ = safe_bench.apply(&mut doc, registry, prefabs);
    if let Some(bid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&bid)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Village Square Bench" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": ""
            }),
        );
    }

    let mut steward = PlaceEntityCommand::from_prefab("npc.ranger", [160.0, 32.0]);
    let _ = steward.apply(&mut doc, registry, prefabs);
    let steward_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("square steward placed");
    if let Some(rec) = doc.entities.get_mut(&steward_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Square Steward" }),
        );
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Square Steward",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Check the square board to see what changed while you were away."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/guide.pscript" }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-32.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-256.0, 128.0], [224.0, 128.0], [256.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, board_id, steward_id)
}

/// Builds the game-agnostic `"Errand / Notice Board"` in-builder recipe scene (`T-111`):
/// `Notice Board` (`behaviors/errand_notice_board.pscript`), `Creek Marker`, and `Square Carpenter`.
pub fn build_errand_notice_board_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Errand Notice Board", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for gy in -6..=5 {
            for gx in -10..=9 {
                let pos = IVec2::new(gx, gy);
                let in_square = (-5..=5).contains(&gx) && (-2..=3).contains(&gy);
                let in_bridge_path = (5..=9).contains(&gx) && (0..=1).contains(&gy);
                let in_creek = (-8..=-6).contains(&gx) && (-5..=-3).contains(&gy);
                let tid = if in_creek {
                    5
                } else if in_square || in_bridge_path {
                    3
                } else {
                    1
                };
                ground.set_tile(pos, tid);
            }
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for gy in -5..=-3 {
            for gx in -8..=-6 {
                col.set_tile(IVec2::new(gx, gy), 8);
            }
        }
    }

    let mut hall = PlaceEntityCommand::from_prefab("prop.cottage", [-64.0, -128.0]);
    let _ = hall.apply(&mut doc, registry, prefabs);
    if let Some(hid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&hid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Village Hall" }));
    }

    let mut board = PlaceEntityCommand::from_prefab("prop.signpost", [-32.0, -32.0]);
    let _ = board.apply(&mut doc, registry, prefabs);
    let board_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("notice board placed");
    if let Some(rec) = doc.entities.get_mut(&board_id) {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Notice Board" }));
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Village Notice Board: Offered, Accepted, Ready, Done."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/errand_notice_board.pscript" }),
        );
    }

    let mut marker = PlaceEntityCommand::from_prefab("prop.waystone", [96.0, -32.0]);
    let _ = marker.apply(&mut doc, registry, prefabs);
    if let Some(mid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&mid)
    {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Creek Marker" }));
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": "Creek bridge timber marker."
            }),
        );
    }

    let mut carpenter = PlaceEntityCommand::from_prefab("npc.ranger", [160.0, 32.0]);
    let _ = carpenter.apply(&mut doc, registry, prefabs);
    let carpenter_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("square carpenter placed");
    if let Some(rec) = doc.entities.get_mut(&carpenter_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Square Carpenter" }),
        );
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Square Carpenter",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Check the notice board for today's bridge timber count."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/guide.pscript" }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-32.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-256.0, 128.0], [224.0, 128.0], [256.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, board_id, carpenter_id)
}

/// Builds the game-agnostic `"Practice Trial / Tactical Challenge"` in-builder recipe scene (`T-115`):
/// `Practice Ring Post` (`behaviors/practice_trial.pscript`), `Ring Boundary Stone`, and `Ring Coach`.
pub fn build_practice_trial_template_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> (
    SceneDocument,
    engine_scene::SceneEntityId,
    engine_scene::SceneEntityId,
) {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Practice Trial", 32);

    if let Some(ground) = doc.layer_mut("Ground") {
        for gy in -6..=5 {
            for gx in -10..=9 {
                let pos = IVec2::new(gx, gy);
                let in_ring = (-5..=5).contains(&gx) && (-2..=3).contains(&gy);
                let in_east_walk = (5..=9).contains(&gx) && (0..=1).contains(&gy);
                let in_pond = (-8..=-6).contains(&gx) && (-5..=-3).contains(&gy);
                let tid = if in_pond {
                    5
                } else if in_ring || in_east_walk {
                    3
                } else {
                    1
                };
                ground.set_tile(pos, tid);
            }
        }
    }

    if let Some(col) = doc.layer_mut("Collision") {
        for gy in -5..=-3 {
            for gx in -8..=-6 {
                col.set_tile(IVec2::new(gx, gy), 8);
            }
        }
    }

    let mut hall = PlaceEntityCommand::from_prefab("prop.cottage", [-64.0, -128.0]);
    let _ = hall.apply(&mut doc, registry, prefabs);
    if let Some(hid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&hid)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Training Pavilion" }),
        );
    }

    let mut ring_post = PlaceEntityCommand::from_prefab("prop.signpost", [-32.0, -32.0]);
    let _ = ring_post.apply(&mut doc, registry, prefabs);
    let ring_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("practice ring post placed");
    if let Some(rec) = doc.entities.get_mut(&ring_id) {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Practice Ring Post" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "signpost",
                "solid": true,
                "caption": "Village Practice Ring: prep check, two bouts, safe exit."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/practice_trial.pscript" }),
        );
    }

    let mut marker = PlaceEntityCommand::from_prefab("prop.waystone", [96.0, -32.0]);
    let _ = marker.apply(&mut doc, registry, prefabs);
    if let Some(mid) = doc.entities.keys().next_back().copied()
        && let Some(rec) = doc.entities.get_mut(&mid)
    {
        rec.components.insert(
            "engine.name".to_owned(),
            json!({ "value": "Ring Boundary Stone" }),
        );
        rec.components.insert(
            "sample.prop".to_owned(),
            json!({
                "sprite_kind": "waystone",
                "solid": true,
                "caption": "Practice ring boundary marker."
            }),
        );
    }

    let mut coach = PlaceEntityCommand::from_prefab("npc.ranger", [160.0, 32.0]);
    let _ = coach.apply(&mut doc, registry, prefabs);
    let coach_id = doc
        .entities
        .keys()
        .next_back()
        .copied()
        .expect("ring coach placed");
    if let Some(rec) = doc.entities.get_mut(&coach_id) {
        rec.components
            .insert("engine.name".to_owned(), json!({ "value": "Ring Coach" }));
        rec.components.insert(
            "sample.npc".to_owned(),
            json!({
                "display_name": "Ring Coach",
                "walk_speed": 0.0,
                "patrol_mode": "idle",
                "patrol_span_tiles": 1,
                "greeting": "Check the ring post when your squad and pack are ready."
            }),
        );
        rec.components.insert(
            "patina.behavior".to_owned(),
            json!({ "asset": "behaviors/guide.pscript" }),
        );
    }

    let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [-32.0, 64.0]);
    let _ = spawn.apply(&mut doc, registry, prefabs);

    for pos in [[-256.0, 128.0], [224.0, 128.0], [256.0, -160.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    (doc, ring_id, coach_id)
}
