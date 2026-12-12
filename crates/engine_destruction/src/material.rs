//! Structural materials: density and the strengths a bond made of the material carries per
//! square metre of contact. Numbers are game physics tuned near real values, not civil
//! engineering; every one is data a creator or agent can override.
use serde::{Deserialize, Serialize};

/// A structural material. Strengths are in pascals (newtons per square metre of contact).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    /// Stable name, e.g. `"concrete"`.
    pub name: String,
    pub density_kg_m3: f64,
    /// Strength against crushing.
    pub compressive_pa: f64,
    /// Strength against pulling apart; also what resists bending.
    pub tensile_pa: f64,
    /// Strength against sliding across the contact.
    pub shear_pa: f64,
}

/// The built-in materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialPreset {
    /// Heavy, strong in compression, brittle in tension.
    Concrete,
    /// Between concrete and wood.
    Brick,
    /// Between concrete and wood, heavier and stronger than brick.
    Rock,
    /// Light, directional, comparatively strong in tension.
    Wood,
    /// Strong everywhere; bends and tears before it shatters (later phases).
    Metal,
    /// Fragile, little structural value.
    Glass,
}

impl MaterialPreset {
    /// Every built-in material, in a stable order.
    pub const ALL: [Self; 6] = [
        Self::Concrete,
        Self::Brick,
        Self::Rock,
        Self::Wood,
        Self::Metal,
        Self::Glass,
    ];

    /// The preset's stable name, as stored in scenes and shown by tools.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Concrete => "concrete",
            Self::Brick => "brick",
            Self::Rock => "rock",
            Self::Wood => "wood",
            Self::Metal => "metal",
            Self::Glass => "glass",
        }
    }

    /// The preset's material values.
    #[must_use]
    pub fn material(self) -> Material {
        let (name, density, compressive, tensile, shear) = match self {
            Self::Concrete => ("concrete", 2400.0, 30.0e6, 3.0e6, 4.0e6),
            Self::Brick => ("brick", 1900.0, 15.0e6, 1.5e6, 2.0e6),
            Self::Rock => ("rock", 2600.0, 60.0e6, 5.0e6, 8.0e6),
            Self::Wood => ("wood", 500.0, 30.0e6, 20.0e6, 5.0e6),
            Self::Metal => ("metal", 7850.0, 250.0e6, 250.0e6, 150.0e6),
            Self::Glass => ("glass", 2500.0, 20.0e6, 1.0e6, 1.0e6),
        };
        Material {
            name: name.to_owned(),
            density_kg_m3: density,
            compressive_pa: compressive,
            tensile_pa: tensile,
            shear_pa: shear,
        }
    }
}
