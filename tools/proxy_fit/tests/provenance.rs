//! The hand-rolled SHA-256 and the fixture rules (L2a addendum §3, tests 13 and 14).

mod fixture;

use fixture::{FILES, README};
use patina_proxy_fit::sha256::{Sha256, hex, hex_digest};
use serde_json::Value;

#[test]
fn sha256_matches_nist_vectors() {
    // FIPS 180-4 / NIST CSRC example values
    assert_eq!(
        hex_digest(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex_digest(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let two_block = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(two_block.len() * 8, 448);
    assert_eq!(
        hex_digest(two_block),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        hex_digest(&million),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    // streaming in uneven pieces equals one shot, across every block boundary case
    for n in [0usize, 1, 55, 56, 63, 64, 65, 119, 120, 1000] {
        let data: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
        let mut h = Sha256::new();
        for c in data.chunks(13) {
            h.update(c);
        }
        assert_eq!(hex(&h.finish()), hex_digest(&data), "{n} bytes");
    }
}

const ALLOWED_WORDS: &[&str] = &[
    "a",
    "above",
    "abs",
    "alpha",
    "and",
    "apex",
    "applies",
    "arching",
    "are",
    "arms",
    "art",
    "as",
    "att",
    "attachment",
    "axis",
    "b",
    "back",
    "bands",
    "base",
    "bbox",
    "below",
    "bits",
    "block",
    "body",
    "bollard",
    "boundary",
    "box",
    "branch",
    "building",
    "bun",
    "bytes",
    "c",
    "canopy",
    "cape",
    "capsule",
    "carve",
    "carved",
    "case",
    "cast",
    "caster",
    "casts",
    "center",
    "changed",
    "channels",
    "character",
    "class",
    "color",
    "coloured",
    "contact",
    "conventions",
    "crop",
    "curtain",
    "cutoff",
    "cylinder",
    "d",
    "diffs",
    "door",
    "drape",
    "e",
    "east",
    "eave",
    "ellipsoid",
    "emissive",
    "exc",
    "exception",
    "exit",
    "export",
    "exporter",
    "f",
    "false",
    "feet",
    "figure",
    "fit",
    "fixture",
    "fixtures",
    "flare",
    "flat",
    "flips",
    "foliage",
    "foot",
    "footprint",
    "fraction",
    "fractions",
    "from",
    "front",
    "fronts",
    "g",
    "gable",
    "generic",
    "glow",
    "grid",
    "ground",
    "group",
    "h",
    "hair",
    "head",
    "hold",
    "house",
    "hut",
    "i",
    "ii",
    "iii",
    "image",
    "in",
    "inside",
    "intensity",
    "iv",
    "json",
    "kind",
    "kit",
    "l",
    "lamp",
    "length",
    "lighting",
    "lights",
    "lobes",
    "lower",
    "lowest",
    "luma",
    "major",
    "map",
    "mask",
    "masks",
    "max",
    "min",
    "miss",
    "name",
    "names",
    "near",
    "nm",
    "normal",
    "not",
    "note",
    "notes",
    "null",
    "numeric",
    "numpy",
    "object",
    "objects",
    "odd",
    "on",
    "only",
    "opaque",
    "outside",
    "overhang",
    "pane",
    "part",
    "parts",
    "pass",
    "patch",
    "path",
    "pillow",
    "pivot",
    "plane",
    "plf",
    "png",
    "pos",
    "post",
    "preset",
    "prop",
    "proposal",
    "proposed",
    "provenance",
    "proxies",
    "proxy",
    "px",
    "py",
    "python",
    "r",
    "radii",
    "radius",
    "raw",
    "reader",
    "readme",
    "receiver",
    "recipe",
    "records",
    "rects",
    "ref",
    "reference",
    "rel",
    "rendered",
    "reviewed",
    "rgb",
    "ridge",
    "rle",
    "role",
    "roof",
    "root",
    "roots",
    "round",
    "row",
    "rows",
    "rule",
    "run",
    "s",
    "scale",
    "scene",
    "screen",
    "screenfit",
    "seed",
    "sha",
    "shaped",
    "shed",
    "silhouette",
    "skirt",
    "slab",
    "small",
    "source",
    "sprite",
    "status",
    "steps",
    "strength",
    "synthetic",
    "table",
    "target",
    "texel",
    "the",
    "their",
    "thickness",
    "tint",
    "to",
    "tree",
    "true",
    "trunk",
    "type",
    "uncovered",
    "units",
    "values",
    "variants",
    "version",
    "w",
    "wall",
    "walls",
    "want",
    "west",
    "width",
    "window",
    "wood",
    "world",
    "wrap",
    "x",
    "y",
];

/// Every word of a whitespace token that is not a number, a bit pattern or a hash.
fn check_token(name: &str, tok: &str) {
    // A number or bit pattern needs a digit: a letters-only hex word such as "face" still goes
    // through the allowlist.
    let numeric = tok.chars().any(|c| c.is_ascii_digit())
        && tok
            .split(':')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_hexdigit()));
    if tok.starts_with("f:") || tok.starts_with("d:") || numeric {
        return;
    }
    for word in tok
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
    {
        let lw = word.to_ascii_lowercase();
        assert!(
            ALLOWED_WORDS.contains(&lw.as_str()),
            "{name}: word {word:?} (in {tok:?}) is not on the generic allowlist"
        );
    }
}

fn check_json(name: &str, v: &Value) {
    match v {
        Value::String(s) => s.split_whitespace().for_each(|t| check_token(name, t)),
        Value::Array(a) => a.iter().for_each(|x| check_json(name, x)),
        Value::Object(o) => {
            for (k, x) in o {
                check_token(name, k);
                check_json(name, x);
            }
        }
        _ => {}
    }
}

const LP: &str =
    "lighting_proxies.py sha256 7b56af0b3fd54ce5c4eb87f6d8c8495fd0f58cb501621304c56745e2ef98f5d7";
const R2: &str = "proxies_reference.json r2 sha256 504294fb126295cf3e8ab587dee81598312d039a568da65e01b16140dd572c69";
const E1: &str =
    "export_l1_fixtures.py sha256 667b43a1b262353ad571442695865103d425f4859390d7372ed773122440a37c";
const VERSIONS: &str = "numpy 2.5.4 python 3.12.10 pillow 12.3.0";

fn exporter_sha(text: &str) -> &str {
    let i = text.find("exporter sha256 ").expect("exporter provenance") + 16;
    let h = &text[i..i + 64];
    assert!(
        h.bytes().all(|c| c.is_ascii_hexdigit()),
        "exporter hash {h}"
    );
    h
}

#[test]
fn fixtures_are_small_generic_and_provenanced() {
    let total: usize = FILES
        .iter()
        .map(|(_, t)| t.bytes().filter(|b| *b != b'\r').count())
        .sum::<usize>()
        + README.bytes().filter(|b| *b != b'\r').count();
    assert!(
        total <= 300 * 1024,
        "fixtures are {total} bytes (cap 300 KB)"
    );
    let exporter = exporter_sha(README).to_string();
    for (name, text) in FILES {
        if name.ends_with(".plf") {
            for h in [LP, R2, E1, VERSIONS] {
                assert!(text.contains(h), "{name}: provenance {h}");
            }
            assert_eq!(exporter_sha(text), exporter, "{name}: one exporter run");
            for line in text.lines() {
                line.split_whitespace().for_each(|t| check_token(name, t));
            }
        } else {
            let v: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            check_json(name, &v);
        }
    }
    let r2: Value = serde_json::from_str(fixture::file("r2_generic.json")).expect("r2");
    let prov = r2["conventions"]["provenance"]
        .as_str()
        .expect("r2 provenance");
    assert!(prov.contains(&format!("exporter sha256 {exporter}")) && prov.contains(LP));
    for h in [LP, R2, E1] {
        let hash = h.rsplit(' ').next().expect("hash");
        assert!(README.contains(hash), "README: {h}");
    }
    assert!(README.contains("numpy 2.5.4, Python 3.12.10, Pillow 12.3.0"));
}
