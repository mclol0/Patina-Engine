//! `patina-proxy-fit`: checks light-proxy sidecars and imports the L0 r2 proxy table
//! (ADR-0007 L2a). Exit codes: 0 pass; 1 a check failed (reports are still written); 2 input
//! error (usage, I/O, sha256, schema, missing rows).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use patina_proxy_fit::check::check_object;
use patina_proxy_fit::import::{Extra, ImportInputs, KitIndex, RowsSource, import_r2, parse_rows};
use patina_proxy_fit::screenfit::compare_expected;
use patina_proxy_fit::sidecar::{PresetTable, Sidecar, parse_presets};
use serde_json::Value;

const USAGE: &str = "usage:
  patina-proxy-fit check SIDECAR --art-root DIR [--presets FILE] [--expect SCREENFIT_JSON]
                   [--report OUT_JSON] [--write-report OUT_SIDECAR]
  patina-proxy-fit import-r2 --r2 FILE --kit-index FILE [--art-root DIR]
                   [--extra NAME=PATH:SHA256]... --presets FILE (--screenfit FILE | --rows FILE)
                   --out FILE
exit codes: 0 pass; 1 a check failed (reports are still written); 2 input error";

enum Fail {
    /// Exit 2.
    Input(String),
    /// Exit 1.
    Check(String),
}

struct Args {
    pos: Vec<String>,
    opts: BTreeMap<String, Vec<String>>,
}

impl Args {
    fn parse(a: &[String], known: &[&str]) -> Result<Self, Fail> {
        let mut pos = Vec::new();
        let mut opts: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut it = a.iter();
        while let Some(t) = it.next() {
            if let Some(name) = t.strip_prefix("--") {
                if !known.contains(&name) {
                    return Err(Fail::Input(format!("unknown option --{name}\n{USAGE}")));
                }
                let v = it
                    .next()
                    .ok_or_else(|| Fail::Input(format!("--{name} needs a value")))?;
                opts.entry(name.to_string()).or_default().push(v.clone());
            } else {
                pos.push(t.clone());
            }
        }
        Ok(Self { pos, opts })
    }

    fn one(&self, k: &str) -> Result<Option<&str>, Fail> {
        match self.opts.get(k).map(Vec::as_slice) {
            None | Some([]) => Ok(None),
            Some([v]) => Ok(Some(v)),
            Some(_) => Err(Fail::Input(format!("--{k} given twice"))),
        }
    }

    fn required(&self, k: &str) -> Result<&str, Fail> {
        self.one(k)?
            .ok_or_else(|| Fail::Input(format!("--{k} is required\n{USAGE}")))
    }
}

fn read(p: &Path) -> Result<Vec<u8>, Fail> {
    fs::read(p).map_err(|e| Fail::Input(format!("{}: {e}", p.display())))
}

fn read_text(p: &Path) -> Result<String, Fail> {
    String::from_utf8(read(p)?).map_err(|e| Fail::Input(format!("{}: {e}", p.display())))
}

fn write(p: &Path, text: &str) -> Result<(), Fail> {
    fs::write(p, text).map_err(|e| Fail::Input(format!("{}: {e}", p.display())))
}

fn json(p: &Path) -> Result<Value, Fail> {
    serde_json::from_str(&read_text(p)?).map_err(|e| Fail::Input(format!("{}: {e}", p.display())))
}

fn presets(p: Option<&str>) -> Result<Option<PresetTable>, Fail> {
    p.map(|p| {
        parse_presets(&read_text(Path::new(p))?).map_err(|e| Fail::Input(format!("{p}: {e}")))
    })
    .transpose()
}

fn cmd_check(a: &[String]) -> Result<(), Fail> {
    let args = Args::parse(
        a,
        &["art-root", "presets", "expect", "report", "write-report"],
    )?;
    let [sidecar_path] = args.pos.as_slice() else {
        return Err(Fail::Input(format!("check takes one sidecar\n{USAGE}")));
    };
    let sidecar_path = PathBuf::from(sidecar_path);
    let art_root = PathBuf::from(args.required("art-root")?);
    let sidecar = Sidecar::from_json(&read_text(&sidecar_path)?)
        .map_err(|e| Fail::Input(format!("{}: {e}", sidecar_path.display())))?;
    let presets = presets(args.one("presets")?)?;
    let expect = args
        .one("expect")?
        .map(|p| json(Path::new(p)))
        .transpose()?;
    let side_dir = sidecar_path.parent().unwrap_or(Path::new("")).to_path_buf();

    let mut objects = serde_json::Map::new();
    let mut fits = BTreeMap::new();
    let mut all_pass = true;
    for (name, obj) in &sidecar.objects {
        let image = read(&art_root.join(&obj.image))?;
        let mask = match &obj.receiver_mask {
            Some(m) => Some(read(&side_dir.join(&m.path))?),
            None => None,
        };
        let mut rep = check_object(obj, &image, mask.as_deref(), presets.as_ref())
            .map_err(|e| Fail::Input(format!("{name}: {e}")))?;
        let fit = serde_json::to_value(&rep.screenfit).expect("report serializes");
        let full = serde_json::to_value(&rep).expect("report serializes");
        if let Some(exp) = &expect {
            match exp.get("objects").and_then(|o| o.get(name)) {
                Some(want) => rep.failures.extend(
                    compare_expected(&full, want)
                        .into_iter()
                        .map(|d| format!("expect: {d}")),
                ),
                None => rep
                    .failures
                    .push("expect: object not in the expected report".into()),
            }
        }
        if rep.pass() {
            println!("{name}: PASS");
        } else {
            all_pass = false;
            println!("{name}: FAIL: {}", rep.failures.join("; "));
        }
        objects.insert(
            name.clone(),
            serde_json::to_value(&rep).expect("report serializes"),
        );
        fits.insert(name.clone(), fit);
    }
    if let Some(exp) = &expect {
        if exp.get("all_pass").and_then(Value::as_bool) != Some(true) {
            all_pass = false;
            println!("expect: the expected report is not all_pass");
        }
        for name in exp
            .get("objects")
            .and_then(Value::as_object)
            .map(|o| o.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
        {
            if !sidecar.objects.contains_key(&name) {
                all_pass = false;
                println!("{name}: FAIL: expect: object not in the sidecar");
            }
        }
    }
    let report = serde_json::json!({
        "tool": "patina-proxy-fit check",
        "sidecar": sidecar_path.file_name().map(|f| f.to_string_lossy().to_string()),
        "all_pass": all_pass,
        "objects": objects,
    });
    if let Some(p) = args.one("report")? {
        let mut t = serde_json::to_string_pretty(&report).expect("report serializes");
        t.push('\n');
        write(Path::new(p), &t)?;
    }
    if let Some(p) = args.one("write-report")? {
        let mut s = sidecar.clone();
        for (name, o) in &mut s.objects {
            o.screenfit = fits.remove(name);
        }
        write(Path::new(p), &s.to_json())?;
    }
    println!(
        "{} objects: {}",
        sidecar.objects.len(),
        if all_pass { "all pass" } else { "FAIL" }
    );
    if all_pass {
        Ok(())
    } else {
        Err(Fail::Check("a check failed".into()))
    }
}

fn cmd_import(a: &[String]) -> Result<(), Fail> {
    let args = Args::parse(
        a,
        &[
            "r2",
            "kit-index",
            "art-root",
            "extra",
            "presets",
            "screenfit",
            "rows",
            "out",
        ],
    )?;
    if !args.pos.is_empty() {
        return Err(Fail::Input(format!(
            "import-r2 takes no positional arguments\n{USAGE}"
        )));
    }
    let r2_path = PathBuf::from(args.required("r2")?);
    let kit_path = PathBuf::from(args.required("kit-index")?);
    let art_root = match args.one("art-root")? {
        Some(p) => PathBuf::from(p),
        None => kit_path.parent().unwrap_or(Path::new("")).to_path_buf(),
    };
    let extras = args
        .opts
        .get("extra")
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|s| s.parse::<Extra>().map_err(|e| Fail::Input(e.message)))
        .collect::<Result<Vec<_>, _>>()?;
    let presets = presets(Some(args.required("presets")?))?.expect("required");
    let out = PathBuf::from(args.required("out")?);
    let r2 = read_text(&r2_path)?;
    let kit = KitIndex::parse(&read_text(&kit_path)?).map_err(|e| Fail::Input(e.message))?;
    let report;
    let rows_map;
    let rows = match (args.one("screenfit")?, args.one("rows")?) {
        (Some(s), None) => {
            report = json(Path::new(s))?;
            RowsSource::Screenfit(&report)
        }
        (None, Some(r)) => {
            rows_map = parse_rows(&read_text(Path::new(r))?).map_err(|e| Fail::Input(e.message))?;
            RowsSource::Rows(&rows_map)
        }
        _ => {
            return Err(Fail::Input(format!(
                "import-r2 needs exactly one of --screenfit and --rows\n{USAGE}"
            )));
        }
    };
    let read_image = |p: &str| fs::read(art_root.join(p)).map_err(|e| e.to_string());
    let r2_file = r2_path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let sidecar = import_r2(&ImportInputs {
        r2: &r2,
        r2_file: &r2_file,
        kit: &kit,
        extras: &extras,
        presets: &presets,
        rows,
        read_image: &read_image,
    })
    .map_err(|e| {
        if e.code == 1 {
            Fail::Check(e.message)
        } else {
            Fail::Input(e.message)
        }
    })?;
    write(&out, &sidecar.to_json())?;
    println!(
        "imported {} objects from {} to {}",
        sidecar.objects.len(),
        r2_file,
        out.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("check") => cmd_check(&args[1..]),
        Some("import-r2") => cmd_import(&args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => Err(Fail::Input(format!("expected a command\n{USAGE}"))),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail::Check(m)) => {
            eprintln!("patina-proxy-fit: check failed: {m}");
            ExitCode::from(1)
        }
        Err(Fail::Input(m)) => {
            eprintln!("patina-proxy-fit: input error: {m}");
            ExitCode::from(2)
        }
    }
}
