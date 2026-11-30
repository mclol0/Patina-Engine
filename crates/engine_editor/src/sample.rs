//! Game-agnostic sample components, prefabs, tile palette definitions, and the
//! `"Meadowbrook Sample"` starter scene for **Patina Studio** (`EDITOR_DESIGN.md` Sec 2.1).

use engine_core::{Entity, World};
use engine_scene::{
    ComponentDescriptor, ComponentRegistry, FieldKind, FieldSpec, PrefabDocument, PrefabRegistry,
    SceneDocument,
};
use glam::IVec2;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Visual and authoring metadata for one tile in Patina Studio's built-in E1 Tile Palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TilePaletteEntry {
    /// Non-zero tile ID stored inside `TileLayerDoc` (`0` = empty).
    pub id: i32,
    /// Human-readable tile label.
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

/// Built-in 8-tile E1 starter palette used by the Tile Palette panel and `wgpu` viewport atlas.
pub static STUDIO_TILE_PALETTE: &[TilePaletteEntry] = &[
    TilePaletteEntry {
        id: 1,
        name: "Lush Grass",
        layer_hint: "Ground",
        primary_rgba: [72, 152, 84, 255],
        accent_rgba: [96, 178, 102, 255],
        shortcut_digit: 1,
    },
    TilePaletteEntry {
        id: 2,
        name: "Tall Grass",
        layer_hint: "Decor",
        primary_rgba: [44, 118, 68, 255],
        accent_rgba: [82, 168, 98, 255],
        shortcut_digit: 2,
    },
    TilePaletteEntry {
        id: 3,
        name: "Cobble Path",
        layer_hint: "Ground",
        primary_rgba: [186, 158, 118, 255],
        accent_rgba: [152, 126, 90, 255],
        shortcut_digit: 3,
    },
    TilePaletteEntry {
        id: 4,
        name: "Sandy Shore",
        layer_hint: "Ground",
        primary_rgba: [218, 196, 138, 255],
        accent_rgba: [198, 174, 116, 255],
        shortcut_digit: 4,
    },
    TilePaletteEntry {
        id: 5,
        name: "Clear Water",
        layer_hint: "Ground",
        primary_rgba: [52, 128, 196, 255],
        accent_rgba: [110, 184, 236, 255],
        shortcut_digit: 5,
    },
    TilePaletteEntry {
        id: 6,
        name: "Wildflowers",
        layer_hint: "Decor",
        primary_rgba: [78, 156, 88, 255],
        accent_rgba: [242, 198, 76, 255],
        shortcut_digit: 6,
    },
    TilePaletteEntry {
        id: 7,
        name: "Timber Floor",
        layer_hint: "Ground",
        primary_rgba: [148, 104, 68, 255],
        accent_rgba: [116, 78, 48, 255],
        shortcut_digit: 7,
    },
    TilePaletteEntry {
        id: 8,
        name: "Stone Cliff",
        layer_hint: "Collision",
        primary_rgba: [96, 104, 118, 255],
        accent_rgba: [134, 144, 158, 255],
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
            greeting: "Hello traveller! Edit my name or speed in the Inspector.".to_owned(),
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
    /// Cloak/marker RGBA colour (`0.0..=1.0`).
    pub tint: [f32; 4],
}

impl Default for PlayerSpawn {
    fn default() -> Self {
        Self {
            spawn_tag: "default".to_owned(),
            move_speed: 4.5,
            tint: [0.22, 0.82, 0.72, 1.0],
        }
    }
}

/// Sample scenery / prop / trigger component (`"sample.prop"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleProp {
    /// Visual archetype rendered in the viewport (`"oak_tree"`, `"signpost"`, `"boulder"`, `"waystone"`, `"portal_pad"`).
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
    json!("Hello traveller! Edit my name or speed in the Inspector.")
}

static SAMPLE_NPC_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "display_name",
        label: "NPC Name",
        tooltip: "Character name shown above the NPC and in dialogue.",
        category: "Character",
        default_value: def_npc_name,
        step: None,
        hidden: false,
        kind: FieldKind::String,
    },
    FieldSpec {
        name: "walk_speed",
        label: "Walk Speed (tiles/s)",
        tooltip: "Overworld walking speed in tiles per second (0.0 to 12.0).",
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
        label: "Patrol Pattern",
        tooltip: "AI movement loop used during Play-In-Editor.",
        category: "Movement",
        default_value: def_npc_patrol,
        step: None,
        hidden: false,
        kind: FieldKind::Enum(&["idle", "loop", "ping_pong"]),
    },
    FieldSpec {
        name: "patrol_span_tiles",
        label: "Patrol Span (tiles)",
        tooltip: "Distance in tiles the NPC patrols from its origin.",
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
        label: "Greeting Text",
        tooltip: "Dialogue bubble displayed when the player approaches in Play mode.",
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
    json!([0.22, 0.82, 0.72, 1.0])
}

static PLAYER_SPAWN_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "spawn_tag",
        label: "Spawn Tag",
        tooltip: "Identifier matched when entering this scene from a portal.",
        category: "Spawn",
        default_value: def_spawn_tag,
        step: None,
        hidden: false,
        kind: FieldKind::String,
    },
    FieldSpec {
        name: "move_speed",
        label: "Move Speed (tiles/s)",
        tooltip: "Player movement speed during Play-In-Editor preview.",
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
        label: " Tunic Colour",
        tooltip: "RGBA tint applied to the preview player sprite.",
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
        label: "Prop Visual",
        tooltip: "Built-in starter visual used in the viewport.",
        category: "Appearance",
        default_value: def_prop_kind,
        step: None,
        hidden: false,
        kind: FieldKind::Enum(&["oak_tree", "signpost", "boulder", "waystone", "portal_pad"]),
    },
    FieldSpec {
        name: "solid",
        label: "Blocks Movement",
        tooltip: "Whether characters collide with this prop in Play mode.",
        category: "Collision",
        default_value: def_prop_solid,
        step: None,
        hidden: false,
        kind: FieldKind::Bool,
    },
    FieldSpec {
        name: "caption",
        label: "Sign / Trigger Label",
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
        display_name: "NPC Character",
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
        PrefabDocument::new("npc.ranger", "Trail Ranger", "Characters")
            .with_component("engine.name", json!({ "value": "Ranger Rowan" }))
            .with_component(
                "engine.transform",
                json!({ "xy": [0.0, 0.0], "z": 0.0, "rotation_deg": 0.0, "scale_xy": [1.0, 1.0] }),
            )
            .with_component(
                "sample.npc",
                json!({
                    "display_name": "Rowan",
                    "walk_speed": 2.5,
                    "patrol_mode": "ping_pong",
                    "patrol_span_tiles": 3,
                    "greeting": "Mind the tall grass north of the path!"
                }),
            ),
    );

    prefabs.register(
        PrefabDocument::new("prop.oak_tree", "Oak Tree", "Scenery")
            .with_component("engine.name", json!({ "value": "Oak Tree" }))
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
        PrefabDocument::new("trigger.portal", "Area Portal", "Triggers")
            .with_component("engine.name", json!({ "value": "East Gate Portal" }))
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

/// Builds the ready-to-play `"Meadowbrook Sample"` starter scene (`64 px` logical grid).
pub fn build_meadowbrook_sample_scene(
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> SceneDocument {
    use engine_scene::{EditorCommand, PlaceEntityCommand};

    let mut doc = SceneDocument::new_template("Meadowbrook Sample", 64);

    // 1. Paint lush meadow ground, sandy bank, and eastern stream (-7..=7, -4..=4).
    if let Some(ground) = doc.layer_mut("Ground") {
        for y in -4..=4 {
            for x in -7..=7 {
                let tile = if x >= 6 {
                    5 // Clear Water
                } else if x == 5 {
                    4 // Sandy Shore
                } else if y == 0 || (x == 0 && (-2..=2).contains(&y)) {
                    3 // Cobble Path
                } else {
                    1 // Lush Grass
                };
                ground.set_tile(IVec2::new(x, y), tile);
            }
        }
    }

    // 2. Paint tall grass patch & wildflowers on Decor layer.
    if let Some(decor) = doc.layer_mut("Decor") {
        for y in -3..=-2 {
            for x in 1..=4 {
                decor.set_tile(IVec2::new(x, y), 2); // Tall Grass
            }
        }
        decor.set_tile(IVec2::new(-3, -2), 6); // Wildflowers
        decor.set_tile(IVec2::new(-2, 2), 6);
        decor.set_tile(IVec2::new(2, 3), 6);
    }

    // 3. Mark stream tiles as solid on the Collision layer.
    if let Some(col) = doc.layer_mut("Collision") {
        for y in -4..=4 {
            col.set_tile(IVec2::new(6, y), 8);
            col.set_tile(IVec2::new(7, y), 8);
        }
    }

    // 4. Place starter entities using PlaceEntityCommand so every override is registry-validated.
    let mut place_spawn = PlaceEntityCommand::from_prefab("player.spawn", [-256.0, 0.0]);
    let _ = place_spawn.apply(&mut doc, registry, prefabs);

    let mut place_ranger = PlaceEntityCommand::from_prefab("npc.ranger", [64.0, -64.0]);
    let _ = place_ranger.apply(&mut doc, registry, prefabs);

    let mut place_sign = PlaceEntityCommand::from_prefab("prop.signpost", [-64.0, -64.0]);
    let _ = place_sign.apply(&mut doc, registry, prefabs);

    for pos in [[-320.0, -192.0], [-256.0, 192.0], [192.0, 192.0]] {
        let mut tree = PlaceEntityCommand::from_prefab("prop.oak_tree", pos);
        let _ = tree.apply(&mut doc, registry, prefabs);
    }

    let mut portal = PlaceEntityCommand::from_prefab("trigger.portal", [256.0, 0.0]);
    let _ = portal.apply(&mut doc, registry, prefabs);

    doc
}
