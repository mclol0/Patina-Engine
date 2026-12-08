//! Receiver masks (ADR-0007 §4.1, §5; L2a addendum §2.3): the rule grammar, the rule's derived
//! mask, and the reader checks for a mask PNG.
//!
//! Grammar: `rule := term ("and" term)*`, `term := operand op operand` with at least one channel
//! operand, `operand := alpha | R | G | B | 0..255`, `op := > | >= | < | <= | ==`; tokens are
//! separated by whitespace and compare integer bytes. L0's willow rule is
//! `alpha > 8 and R >= G and R < 180`.
//!
//! A mask image read back must be greyscale (L/R8, or R = G = B): the engine reads the red byte
//! `> 127` and the reference thresholds the luma `> 127`, which agree only then.

use std::fmt;

use crate::sprite::Sprite;

/// One operand of a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand {
    Alpha,
    R,
    G,
    B,
    Byte(u8),
}

impl Operand {
    fn parse(t: &str) -> Option<Self> {
        Some(match t {
            "alpha" => Self::Alpha,
            "R" => Self::R,
            "G" => Self::G,
            "B" => Self::B,
            _ if !t.is_empty() && t.len() <= 3 && t.bytes().all(|c| c.is_ascii_digit()) => {
                Self::Byte(t.parse().ok()?)
            }
            _ => return None,
        })
    }

    fn is_channel(self) -> bool {
        !matches!(self, Self::Byte(_))
    }

    fn value(self, rgba: [u8; 4]) -> u8 {
        match self {
            Self::R => rgba[0],
            Self::G => rgba[1],
            Self::B => rgba[2],
            Self::Alpha => rgba[3],
            Self::Byte(b) => b,
        }
    }
}

/// A comparison operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
}

impl Op {
    fn parse(t: &str) -> Option<Self> {
        Some(match t {
            ">" => Self::Gt,
            ">=" => Self::Ge,
            "<" => Self::Lt,
            "<=" => Self::Le,
            "==" => Self::Eq,
            _ => return None,
        })
    }

    fn apply(self, a: u8, b: u8) -> bool {
        match self {
            Self::Gt => a > b,
            Self::Ge => a >= b,
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Eq => a == b,
        }
    }
}

/// `lhs op rhs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Term {
    pub lhs: Operand,
    pub op: Op,
    pub rhs: Operand,
}

/// A parsed mask rule: the conjunction of its terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskRule {
    pub terms: Vec<Term>,
}

/// Why a rule or a mask image was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaskError {
    /// The rule does not follow the grammar.
    Rule(String),
    /// The mask image is coloured (some texel has R ≠ G or G ≠ B).
    Coloured { x: u32, y: u32 },
    /// The mask image's size differs from the sprite's.
    Size { mask: [u32; 2], sprite: [u32; 2] },
    /// `byte > 127` differs from the rule on this many texels.
    Mismatch { texels: usize },
}

impl MaskError {
    /// The CLI exit code: a bad rule is input (2); the image checks are failed checks (1).
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Rule(_) => 2,
            _ => 1,
        }
    }
}

impl fmt::Display for MaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rule(e) => write!(f, "mask rule: {e}"),
            Self::Coloured { x, y } => {
                write!(
                    f,
                    "coloured mask: texel ({x}, {y}) has R, G, B not all equal"
                )
            }
            Self::Size { mask, sprite } => write!(
                f,
                "mask is {}x{}, the sprite {}x{}",
                mask[0], mask[1], sprite[0], sprite[1]
            ),
            Self::Mismatch { texels } => {
                write!(f, "mismatched mask: {texels} texels differ from the rule")
            }
        }
    }
}

impl std::error::Error for MaskError {}

impl MaskRule {
    pub fn parse(rule: &str) -> Result<Self, MaskError> {
        let toks: Vec<&str> = rule.split_whitespace().collect();
        if toks.is_empty() {
            return Err(MaskError::Rule("empty rule".into()));
        }
        let mut terms = Vec::new();
        let mut i = 0;
        loop {
            let t = toks
                .get(i..i + 3)
                .ok_or_else(|| MaskError::Rule(format!("incomplete term at token {i}")))?;
            let lhs = Operand::parse(t[0])
                .ok_or_else(|| MaskError::Rule(format!("bad operand {:?}", t[0])))?;
            let op = Op::parse(t[1])
                .ok_or_else(|| MaskError::Rule(format!("bad operator {:?}", t[1])))?;
            let rhs = Operand::parse(t[2])
                .ok_or_else(|| MaskError::Rule(format!("bad operand {:?}", t[2])))?;
            if !lhs.is_channel() && !rhs.is_channel() {
                return Err(MaskError::Rule(format!(
                    "term {} {} {} has no channel",
                    t[0], t[1], t[2]
                )));
            }
            terms.push(Term { lhs, op, rhs });
            i += 3;
            match toks.get(i) {
                None => break,
                Some(&"and") => i += 1,
                Some(t) => return Err(MaskError::Rule(format!("expected \"and\", found {t:?}"))),
            }
        }
        Ok(Self { terms })
    }

    /// The rule on one texel's RGBA bytes.
    pub fn eval(&self, rgba: [u8; 4]) -> bool {
        self.terms
            .iter()
            .all(|t| t.op.apply(t.lhs.value(rgba), t.rhs.value(rgba)))
    }

    /// The rule on every texel, row-major.
    pub fn derive(&self, sprite: &Sprite) -> Vec<bool> {
        sprite
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| self.eval(*p))
            .collect()
    }
}

/// Reads a decoded mask image: every texel must have R = G = B (an L/R8 PNG decodes so), and a
/// texel is inside iff its red byte is `> 127` (the engine's `ReceiverMask` rule).
pub fn read_mask(mask: &Sprite) -> Result<Vec<bool>, MaskError> {
    let mut out = Vec::with_capacity((mask.width * mask.height) as usize);
    for (i, p) in mask.rgba.as_chunks::<4>().0.iter().enumerate() {
        if p[0] != p[1] || p[1] != p[2] {
            let i = i as u32;
            return Err(MaskError::Coloured {
                x: i % mask.width,
                y: i / mask.width,
            });
        }
        out.push(p[0] > 127);
    }
    Ok(out)
}

/// Checks a mask image against the rule on `sprite`: greyscale, the sprite's size, and
/// `byte > 127` equal to the rule on every texel. Returns the inside count.
pub fn check_mask(rule: &MaskRule, sprite: &Sprite, mask: &Sprite) -> Result<usize, MaskError> {
    if (mask.width, mask.height) != (sprite.width, sprite.height) {
        return Err(MaskError::Size {
            mask: [mask.width, mask.height],
            sprite: [sprite.width, sprite.height],
        });
    }
    let read = read_mask(mask)?;
    let want = rule.derive(sprite);
    let texels = read.iter().zip(&want).filter(|(a, b)| a != b).count();
    if texels != 0 {
        return Err(MaskError::Mismatch { texels });
    }
    Ok(read.iter().filter(|&&v| v).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar_accepts_the_l0_rule_and_rejects_the_rest() {
        let r = MaskRule::parse("alpha > 8 and R >= G and R < 180").unwrap();
        assert_eq!(r.terms.len(), 3);
        assert!(r.eval([179, 179, 0, 9]));
        assert!(!r.eval([180, 179, 0, 9]));
        assert!(!r.eval([100, 101, 0, 9]));
        assert!(!r.eval([100, 100, 0, 8]));
        assert!(MaskRule::parse("B == 255").unwrap().eval([0, 0, 255, 0]));
        for bad in [
            "",
            "alpha >",
            "alpha > 8 and",
            "alpha > 8 or R > 1",
            "8 > 9",
            "alpha => 8",
            "A > 8",
            "alpha > 256",
            "alpha > -1",
            "r > 8",
        ] {
            assert!(MaskRule::parse(bad).is_err(), "{bad:?}");
        }
    }
}
