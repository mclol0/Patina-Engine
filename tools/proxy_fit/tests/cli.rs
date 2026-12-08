//! `patina-proxy-fit` exit codes (L2a addendum §3, test 11): 0 pass, 1 a check failed (reports
//! still written), 2 input error. Runs the built binary in `CARGO_TARGET_TMPDIR`.

mod fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fixture::{file, load_screenfit, png_rgb, png_rgba, r2_inputs, rule_mask_png};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_patina-proxy-fit");

fn run(args: &[&str]) -> (i32, String, String) {
    let o: Output = Command::new(BIN).args(args).output().expect("binary runs");
    (
        o.status.code().expect("exit code"),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

fn workdir() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("proxy_fit_cli");
    if d.exists() {
        fs::remove_dir_all(&d).expect("clean");
    }
    fs::create_dir_all(d.join("art")).expect("mkdir");
    fs::create_dir_all(d.join("out/masks")).expect("mkdir");
    d
}

#[test]
fn cli_exit_codes() {
    let d = workdir();
    let inp = r2_inputs();
    for (p, bytes) in &inp.images {
        fs::write(d.join(p), bytes).expect("image");
    }
    fs::write(d.join("kit_index.json"), &inp.kit_json).expect("kit");
    fs::write(d.join("r2.json"), file("r2_generic.json")).expect("r2");
    fs::write(d.join("presets.json"), file("presets_generic.json")).expect("presets");
    fs::write(d.join("report.json"), inp.report.to_string()).expect("report");
    let rows: Value = json!({"gable_house": {"art_rows": inp.report["objects"]["gable_house"]["iv_building_rows"]["rows"]
        .as_object().expect("rows").iter()
        .map(|(k, v)| (k.clone(), json!({"row": v["art"], "how": v["how"]})))
        .collect::<serde_json::Map<String, Value>>()}});
    fs::write(d.join("rows.json"), rows.to_string()).expect("rows");
    let extra = format!(
        "figure_crop={}:{}",
        inp.extras[0].path, inp.extras[0].sha256
    );
    let sc = d.join("out/sc.json");
    let (kit_path, presets_path) = (d.join("kit_index.json"), d.join("presets.json"));
    let import = |extra_args: &[&str], out: &Path| {
        let mut a = vec![
            "import-r2",
            "--kit-index",
            s(&kit_path),
            "--extra",
            &extra,
            "--presets",
            s(&presets_path),
            "--out",
            s(out),
        ];
        a.extend_from_slice(extra_args);
        run(&a)
    };

    // import-r2: 0, with --screenfit or --rows
    let (c, out, err) = import(
        &[
            "--r2",
            s(&d.join("r2.json")),
            "--screenfit",
            s(&d.join("report.json")),
        ],
        &sc,
    );
    assert_eq!(c, 0, "{out}{err}");
    let (c, ..) = import(
        &[
            "--r2",
            s(&d.join("r2.json")),
            "--rows",
            s(&d.join("rows.json")),
        ],
        &d.join("out/sc_rows.json"),
    );
    assert_eq!(c, 0);
    // the tree's receiver mask, next to the sidecar
    let objs = load_screenfit();
    let tree = objs.iter().find(|o| o.name == "tree_drape").expect("tree");
    let rule = "alpha > 8 and R >= G and R < 180";
    fs::write(
        d.join("out/masks/tree_drape.png"),
        rule_mask_png(&tree.sprite(), rule),
    )
    .expect("mask");

    // check: 0, report written; --expect against its own report: 0
    let rep = d.join("out/report.json");
    let (c, out, err) = run(&[
        "check",
        s(&sc),
        "--art-root",
        s(&d),
        "--presets",
        s(&d.join("presets.json")),
        "--report",
        s(&rep),
        "--write-report",
        s(&d.join("out/sc_report.json")),
    ]);
    assert_eq!(c, 0, "{out}{err}");
    assert!(out.contains("7 objects: all pass"), "{out}");
    let report: Value =
        serde_json::from_str(&fs::read_to_string(&rep).expect("report")).expect("json");
    assert_eq!(report["all_pass"], true);
    assert_eq!(
        report["objects"]["figure_crop"]["pivot_px"],
        json!([19, 58])
    );
    assert!(report["objects"]["figure_crop"]["cropped_rgba_sha256"].is_string());
    let with_fit: Value =
        serde_json::from_str(&fs::read_to_string(d.join("out/sc_report.json")).expect("sc"))
            .expect("json");
    assert_eq!(
        with_fit["objects"]["gable_house"]["screenfit"]["pass"],
        true
    );
    let (c, ..) = run(&["check", s(&sc), "--art-root", s(&d), "--expect", s(&rep)]);
    assert_eq!(c, 0);

    // 1: an expected value differs (the report is still written)
    let mut e2 = report.clone();
    e2["objects"]["tree_round"]["opaque_px"] = json!(1);
    fs::write(d.join("out/e2.json"), e2.to_string()).expect("e2");
    let rep2 = d.join("out/report2.json");
    let (c, out, _) = run(&[
        "check",
        s(&sc),
        "--art-root",
        s(&d),
        "--expect",
        s(&d.join("out/e2.json")),
        "--report",
        s(&rep2),
    ]);
    assert_eq!(c, 1, "{out}");
    assert!(
        out.contains("tree_round: FAIL: expect: /opaque_px"),
        "{out}"
    );
    let r2v: Value = serde_json::from_str(&fs::read_to_string(&rep2).expect("written on failure"))
        .expect("json");
    assert_eq!(r2v["all_pass"], false);

    // 1: a failed screen-fit check (the 3-px near miss), a pivot mismatch, the part cap,
    // a coloured mask
    let base: Value = serde_json::from_str(&fs::read_to_string(&sc).expect("sc")).expect("json");
    let near = objs
        .iter()
        .find(|o| o.name == "nm_bbox3")
        .expect("near miss");
    let mut v = base.clone();
    v["objects"]["gable_house"]["proxy"][2]["min"][0] = json!(near_box_min(near));
    let bad = d.join("out/bad_fit.json");
    fs::write(&bad, v.to_string()).expect("write");
    let (c, out, _) = run(&["check", s(&bad), "--art-root", s(&d)]);
    assert_eq!(c, 1, "{out}");
    assert!(
        out.contains("gable_house: FAIL: (i) bbox; (ii) outside"),
        "{out}"
    );
    let mut v = base.clone();
    v["objects"]["tree_round"]["pivot_px"] = json!([87, 199]);
    fs::write(&bad, v.to_string()).expect("write");
    let (c, out, _) = run(&["check", s(&bad), "--art-root", s(&d)]);
    assert_eq!(c, 1);
    assert!(
        out.contains("tree_round: FAIL: pivot: computed [88, 199] != pivot_px [87, 199]"),
        "{out}"
    );
    let mut v = base.clone();
    let step = v["objects"]["gable_house"]["proxy"][1].clone();
    while v["objects"]["gable_house"]["proxy"]
        .as_array()
        .expect("parts")
        .len()
        < 9
    {
        v["objects"]["gable_house"]["proxy"]
            .as_array_mut()
            .expect("parts")
            .push(step.clone());
    }
    fs::write(&bad, v.to_string()).expect("write");
    let (c, out, _) = run(&["check", s(&bad), "--art-root", s(&d)]);
    assert_eq!(c, 1);
    assert!(
        out.contains("gable_house: FAIL: part cap: 9 parts (max 8)"),
        "{out}"
    );
    let mask_dir = d.join("out/masks");
    let good_mask = fs::read(mask_dir.join("tree_drape.png")).expect("mask");
    let ts = tree.sprite();
    let rgb: Vec<u8> = vec![200, 50, 50]
        .into_iter()
        .chain(std::iter::repeat_n(
            0,
            (ts.width * ts.height * 3 - 3) as usize,
        ))
        .collect();
    fs::write(
        mask_dir.join("tree_drape.png"),
        png_rgb(ts.width, ts.height, &rgb),
    )
    .expect("coloured");
    let (c, out, _) = run(&["check", s(&sc), "--art-root", s(&d)]);
    assert_eq!(c, 1);
    assert!(out.contains("tree_drape: FAIL: coloured mask"), "{out}");
    fs::write(mask_dir.join("tree_drape.png"), &good_mask).expect("restore");

    // 2: input errors
    let (c, ..) = run(&[]);
    assert_eq!(c, 2);
    let (c, ..) = run(&["check", s(&sc)]);
    assert_eq!(c, 2, "--art-root missing");
    let (c, ..) = run(&["check", s(&sc), "--art-root", s(&d), "--bogus", "1"]);
    assert_eq!(c, 2);
    let (c, ..) = run(&["check", s(&d.join("out/none.json")), "--art-root", s(&d)]);
    assert_eq!(c, 2, "missing sidecar");
    fs::write(&bad, "{").expect("write");
    let (c, ..) = run(&["check", s(&bad), "--art-root", s(&d)]);
    assert_eq!(c, 2, "bad json");
    let mut v = base.clone();
    v["objects"]["gable_house"]["art_rows"] = Value::Null;
    v["objects"]["gable_house"]
        .as_object_mut()
        .expect("o")
        .remove("art_rows");
    fs::write(&bad, v.to_string()).expect("write");
    let (c, ..) = run(&["check", s(&bad), "--art-root", s(&d)]);
    assert_eq!(c, 2, "building without rows");
    let art = d.join("art/tree_round.png");
    let good = fs::read(&art).expect("art");
    let other = png_rgba(
        &objs
            .iter()
            .find(|o| o.name == "block")
            .expect("block")
            .sprite(),
    );
    fs::write(&art, other).expect("swap");
    let (c, _, err) = run(&["check", s(&sc), "--art-root", s(&d)]);
    assert_eq!(c, 2, "sha256 mismatch");
    assert!(err.contains("sha256"), "{err}");
    fs::remove_file(&art).expect("rm");
    let (c, ..) = run(&["check", s(&sc), "--art-root", s(&d)]);
    assert_eq!(c, 2, "missing image");
    fs::write(&art, &good).expect("restore");

    // import-r2: 1 for a preset conflict; 2 for missing rows, a bad digest, no rows source
    let mut r: Value = serde_json::from_str(file("r2_generic.json")).expect("r2");
    r["objects"]["gable_house"]["lights"][0]["radius"] = json!(30);
    fs::write(d.join("r2_bad.json"), r.to_string()).expect("write");
    let (c, ..) = import(
        &[
            "--r2",
            s(&d.join("r2_bad.json")),
            "--screenfit",
            s(&d.join("report.json")),
        ],
        &d.join("out/x.json"),
    );
    assert_eq!(c, 1, "preset conflict");
    assert!(!d.join("out/x.json").exists(), "no sidecar on failure");
    fs::write(d.join("rows_empty.json"), "{}").expect("write");
    let (c, ..) = import(
        &[
            "--r2",
            s(&d.join("r2.json")),
            "--rows",
            s(&d.join("rows_empty.json")),
        ],
        &d.join("out/x.json"),
    );
    assert_eq!(c, 2, "building without rows");
    let (c, ..) = import(&["--r2", s(&d.join("r2.json"))], &d.join("out/x.json"));
    assert_eq!(c, 2, "no rows source");
    let mut k: Value = serde_json::from_str(&inp.kit_json).expect("kit");
    k["objects"]["tree_round"]["sha256"] = json!("0".repeat(64));
    fs::write(d.join("kit_index.json"), k.to_string()).expect("write");
    let (c, _, err) = import(
        &[
            "--r2",
            s(&d.join("r2.json")),
            "--screenfit",
            s(&d.join("report.json")),
        ],
        &d.join("out/x.json"),
    );
    assert_eq!(c, 2, "digest");
    assert!(err.contains("sha256"), "{err}");
}

/// The near miss's west-overhang `min.x`.
fn near_box_min(o: &fixture::FitObject) -> f64 {
    match &o.parts[2] {
        patina_proxy_fit::PartDesc::Box { min, .. } => min[0],
        p => panic!("{p:?}"),
    }
}
