use engine_sprite::project::Preview;
use serde_json::{Value, json};

fn pair(ui: &mut egui::Ui, label: &str, value: &mut Value, minimum: u32) {
    let mut p: [u32; 2] = serde_json::from_value(value.clone()).unwrap_or([minimum; 2]);
    ui.horizontal(|ui| {
        ui.label(label);
        let a = ui
            .add(egui::DragValue::new(&mut p[0]).range(minimum..=16384))
            .changed();
        let b = ui
            .add(egui::DragValue::new(&mut p[1]).range(minimum..=16384))
            .changed();
        if a || b {
            *value = json!(p);
        }
    });
}
fn psd_layer_picker(
    ui: &mut egui::Ui,
    include_hidden: &mut Value,
    selected_layers: &mut Value,
    source_id: &str,
    preview: Option<&Preview>,
) {
    let mut hidden = include_hidden.as_bool().unwrap_or(false);
    if ui
        .checkbox(&mut hidden, "Include hidden PSD layers")
        .changed()
    {
        *include_hidden = json!(hidden);
    }
    let Some(p) = preview else {
        return;
    };
    let matching: Vec<&Value> = p
        .layers
        .iter()
        .filter(|l| l["source"].as_str() == Some(source_id))
        .collect();
    if matching.is_empty() {
        return;
    }
    let mut chosen: Vec<String> = selected_layers
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(if chosen.is_empty() {
            "Layers: all visible"
        } else {
            "Layers: selected subset"
        });
        if !chosen.is_empty() && ui.small_button("Reset to all visible").clicked() {
            chosen.clear();
            changed = true;
        }
    });
    for layer in matching {
        let Some(key) = layer["key"].as_str() else {
            continue;
        };
        let depth = layer["depth"].as_u64().unwrap_or(0) as usize;
        let name = layer["name"].as_str().unwrap_or(key);
        let kind = layer["kind"].as_str().unwrap_or("Pixel");
        let vis_tag = if layer["visible"].as_bool().unwrap_or(true) {
            ""
        } else {
            " (hidden)"
        };
        let blend = layer["blend"].as_str().unwrap_or("normal");
        let opacity = layer["opacity"].as_u64().unwrap_or(255);
        let indent = "  ".repeat(depth);
        let label = if kind == "Group" {
            format!("{indent}[Group] {name}{vis_tag}")
        } else {
            format!("{indent}{name}{vis_tag} · {blend} {opacity}/255")
        };
        let mut active = chosen.iter().any(|k| k == key);
        if ui.checkbox(&mut active, label).changed() {
            if active {
                chosen.push(key.to_owned());
            } else {
                chosen.retain(|k| k != key);
            }
            changed = true;
        }
    }
    if changed {
        *selected_layers = json!(chosen);
    }
}

pub(super) fn png(ui: &mut egui::Ui, v: &mut Value, preview: Option<&Preview>) {
    if !v.is_object() {
        return;
    }
    let sources: Vec<(String, String)> = v["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["id"].as_str()?.to_owned(), s["path"].as_str()?.to_owned())))
        .collect();
    let Some((first, _)) = sources.first() else {
        return;
    };
    let psd_sources: Vec<String> = sources
        .iter()
        .filter(|(_, p)| p.to_ascii_lowercase().ends_with(".psd"))
        .map(|(id, _)| id.clone())
        .collect();
    let l = &mut v["layout"];
    let old = l["kind"].as_str().unwrap_or("images").to_owned();
    let mut kind = old.clone();
    egui::ComboBox::from_label("Sprite layout")
        .selected_text(&kind)
        .show_ui(ui, |ui| {
            for (k, label) in [
                ("images", "Individual frames"),
                ("sheet", "Grid sheet"),
                ("rects", "Picked rectangles"),
            ] {
                ui.selectable_value(&mut kind, k.into(), label);
            }
            if !psd_sources.is_empty() {
                ui.selectable_value(&mut kind, "psd_layers".into(), "PSD layers as frames");
            }
        });
    if kind != old {
        *l = match kind.as_str() {
            "sheet" => {
                json!({"kind":"sheet","source":first,"grid":{"kind":"cell_size","size":[16,16]},"spacing":[0,0],"margin":[0,0],"offset":[0,0]})
            }
            "rects" => json!({"kind":"rects","source":first,"regions":[]}),
            "psd_layers" => {
                let psd_first = psd_sources.first().unwrap_or(first);
                json!({"kind":"psd_layers","source":psd_first,"include_hidden":false,"layers":[]})
            }
            _ => json!({"kind":"images"}),
        };
    }
    if kind == "images" {
        if let Some(arr) = v["sources"].as_array_mut() {
            for src in arr {
                let path = src["path"].as_str().unwrap_or("");
                if !path.to_ascii_lowercase().ends_with(".psd") {
                    continue;
                }
                let sid = src["id"].as_str().unwrap_or("").to_owned();
                if !src.get("psd").is_some_and(Value::is_object) {
                    src["psd"] = json!({"include_hidden": false, "layers": []});
                }
                ui.collapsing(format!("PSD layers ({sid})"), |ui| {
                    let mut hidden = src["psd"]["include_hidden"].clone();
                    let mut layers = src["psd"]["layers"].clone();
                    psd_layer_picker(ui, &mut hidden, &mut layers, &sid, preview);
                    if hidden == json!(false) && layers.as_array().is_none_or(Vec::is_empty) {
                        if let Some(obj) = src.as_object_mut() {
                            obj.remove("psd");
                        }
                    } else {
                        src["psd"] = json!({"include_hidden": hidden, "layers": layers});
                    }
                });
            }
        }
        return;
    }
    let selectable: Vec<String> = if kind == "psd_layers" {
        psd_sources
    } else {
        sources.iter().map(|(id, _)| id.clone()).collect()
    };
    let fallback_src = selectable.first().unwrap_or(first);
    let mut src = l["source"].as_str().unwrap_or(fallback_src).to_owned();
    egui::ComboBox::from_label("Source image")
        .selected_text(&src)
        .show_ui(ui, |ui| {
            for name in &selectable {
                ui.selectable_value(&mut src, name.clone(), name);
            }
        });
    l["source"] = json!(src);
    if kind == "psd_layers" {
        let mut hidden = l["include_hidden"].clone();
        let mut layers = l["layers"].clone();
        psd_layer_picker(ui, &mut hidden, &mut layers, &src, preview);
        l["include_hidden"] = hidden;
        if layers.as_array().is_some_and(|a| !a.is_empty()) {
            l["layers"] = layers;
        } else if let Some(obj) = l.as_object_mut() {
            obj.remove("layers");
        }
        return;
    }
    if kind == "sheet" {
        let grid = &mut l["grid"];
        let by_count = grid["kind"] == "count";
        ui.horizontal(|ui| {
            if ui.selectable_label(!by_count, "Cell size").clicked() && by_count {
                *grid = json!({"kind":"cell_size","size":[16,16]});
            }
            if ui.selectable_label(by_count, "Columns × rows").clicked() && !by_count {
                *grid = json!({"kind":"count","columns":1,"rows":1});
            }
        });
        if grid["kind"] == "count" {
            for (key, label) in [("columns", "Columns"), ("rows", "Rows")] {
                let mut n = grid[key].as_u64().unwrap_or(1);
                if ui
                    .add(egui::DragValue::new(&mut n).prefix(label).range(1..=4096))
                    .changed()
                {
                    grid[key] = json!(n);
                }
            }
        } else {
            pair(ui, "Cell pixels", &mut grid["size"], 1);
        }
        for (key, label) in [
            ("margin", "Margins"),
            ("spacing", "Cell spacing"),
            ("offset", "First cell offset"),
        ] {
            pair(ui, label, &mut l[key], 0);
        }
    } else if let Some(regions) = l["regions"].as_array_mut() {
        let mut remove = None;
        for (i, r) in regions.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut name = r["id"].as_str().unwrap_or("").to_owned();
                    if ui.text_edit_singleline(&mut name).changed() {
                        r["id"] = json!(name);
                    }
                    let mut rect: [u32; 4] =
                        serde_json::from_value(r["rect"].clone()).unwrap_or([0, 0, 1, 1]);
                    for (n, title) in rect.iter_mut().zip(["x", "y", "w", "h"]) {
                        ui.add(egui::DragValue::new(n).prefix(title).range(0..=16384));
                    }
                    r["rect"] = json!(rect);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                })
            });
        }
        if let Some(i) = remove {
            regions.remove(i);
        }
        if ui.button("Add source rectangle").clicked() {
            let mut n = regions.len();
            while regions.iter().any(|r| r["id"] == format!("region_{n}")) {
                n += 1;
            }
            regions.push(json!({"id":format!("region_{n}"),"rect":[0,0,1,1]}));
        }
    }
}
pub(super) fn native(ui: &mut egui::Ui, v: &mut Value, preview: Option<&Preview>) {
    if !v.is_object() {
        return;
    }
    let prev = if v["layers"].is_object() {
        "selected"
    } else {
        v["layers"].as_str().unwrap_or("merged")
    }
    .to_owned();
    let mut mode = prev.clone();
    egui::ComboBox::from_label("Layer import")
        .selected_text(&mode)
        .show_ui(ui, |ui| {
            for option in ["merged", "individual", "selected"] {
                ui.selectable_value(&mut mode, option.into(), option);
            }
        });
    if mode != prev {
        v["layers"] = if mode == "selected" {
            json!({"selected":[]})
        } else {
            json!(mode)
        };
    }
    if mode == "selected"
        && let (Some(items), Some(p)) = (v["layers"]["selected"].as_array_mut(), preview)
    {
        for layer in &p.layers {
            let id = &layer["key"];
            let mut active = items.contains(id);
            if ui
                .checkbox(&mut active, layer["name"].as_str().unwrap_or("Layer"))
                .changed()
            {
                if active {
                    items.push(id.clone());
                } else {
                    items.retain(|x| x != id);
                }
            }
        }
    }
    for (key, label) in [
        ("trim", "Trim transparent edges"),
        ("include_hidden", "Include hidden layers"),
    ] {
        let mut val = v[key].as_bool().unwrap_or_default();
        if ui.checkbox(&mut val, label).changed() {
            v[key] = json!(val);
        }
    }
    let mut padding = v["padding"].as_u64().unwrap_or(1);
    if ui
        .add(
            egui::DragValue::new(&mut padding)
                .prefix("Padding ")
                .range(0..=64),
        )
        .changed()
    {
        v["padding"] = json!(padding);
    }
    let mut ppu = v["pixels_per_unit"].as_f64().unwrap_or(1.);
    if ui
        .add(
            egui::DragValue::new(&mut ppu)
                .prefix("Pixels per unit ")
                .range(0.001..=10000.),
        )
        .changed()
    {
        v["pixels_per_unit"] = json!(ppu);
    }
}
