use engine_sprite::project::Preview;
use serde_json::{Value, json};
#[derive(Default)]
pub(super) struct Picks {
    clip: usize,
    frame: usize,
    source: String,
    textures: std::collections::BTreeMap<String, (String, egui::TextureHandle)>,
}
impl Picks {
    pub fn draw(&mut self, ui: &mut egui::Ui, definition: &mut Value, preview: Option<&Preview>) {
        if !definition.is_object() {
            return;
        }
        if definition.get("clips").is_none() {
            definition["clips"] = json!([]);
        }
        let source_by_id: std::collections::BTreeMap<String, String> = definition["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some((s["id"].as_str()?.into(), s["path"].as_str()?.into())))
            .collect();
        let Some(clips) = definition["clips"].as_array_mut() else {
            return;
        };
        ui.collapsing("Animation clips",|ui|{
            if ui.button("Add clip").clicked(){
                let mut n=clips.len()+1;while clips.iter().any(|c|c["id"]==format!("clip_{n}")){n+=1;}
                clips.push(json!({"id":format!("clip_{n}"),"name":format!("Clip {n}"),"direction":"forward","frames":[]}));
                self.clip=clips.len()-1;
            }
            if clips.is_empty(){ui.label("The default clip plays the source frames in order.");return;}
            self.clip=self.clip.min(clips.len()-1);
            egui::ComboBox::from_label("Edit clip").selected_text(clips[self.clip]["name"].as_str().unwrap_or("Clip")).show_ui(ui,|ui|{
                for(i,c)in clips.iter().enumerate(){ui.selectable_value(&mut self.clip,i,c["name"].as_str().unwrap_or("Clip"));}
            });
            if ui.button("Remove clip").clicked(){clips.remove(self.clip);return;}
            let clip=&mut clips[self.clip];
            for (key,label)in [("id","Stable ID"),("name","Display name")]{
                let mut text=clip[key].as_str().unwrap_or("").to_owned();ui.horizontal(|ui|{ui.label(label);if ui.text_edit_singleline(&mut text).changed(){clip[key]=json!(text);}});
            }
            let mut direction=clip["direction"].as_str().unwrap_or("forward").to_owned();
            egui::ComboBox::from_label("Direction").selected_text(&direction).show_ui(ui,|ui|for dir in ["forward","reverse","pingpong","pingpong_reverse"]{ui.selectable_value(&mut direction,dir.into(),dir);});
            clip["direction"]=json!(direction);
            let mut repeat=clip["repeat"].as_u64().unwrap_or_default(); if ui.add(egui::DragValue::new(&mut repeat).prefix("Repeat (0 loops) ").range(0..=65535)).changed(){clip["repeat"]=json!(repeat);}
            let Some(frames)=clip["frames"].as_array_mut()else{return;};
            if let Some(p)=preview && !p.catalog.is_empty(){
                self.frame=self.frame.min(p.catalog.len()-1);
                if !source_by_id.contains_key(&self.source){self.source=p.catalog[self.frame]["source"].as_str().unwrap_or("").into();}
                egui::ComboBox::from_label("Pick from image").selected_text(&self.source).show_ui(ui,|ui|for id in source_by_id.keys(){ui.selectable_value(&mut self.source,id.clone(),id);});
                if let Some(path)=source_by_id.get(&self.source) && let (Some(image),Some(digest))=(p.inputs.get(path),p.sources.get(path)){
                    if self.textures.get(path).is_none_or(|(last,_)|last!=digest){
                        self.textures.insert(path.clone(),(digest.clone(),ui.ctx().load_texture(format!("sprite-picks-{path}"),egui::ColorImage::from_rgba_unmultiplied([image.width as usize,image.height as usize],&image.rgba8),egui::TextureOptions::NEAREST)));
                    }
                    let tex=&self.textures[path].1;
                    let size=tex.size_vec2();
                    let zoom=(ui.available_width().min(360.)/size.x).min(220./size.y).clamp(0.01,8.);
                    let hit=ui.add(egui::Image::new((tex.id(),size*zoom)).sense(egui::Sense::click()));
                    for (i,f) in p.catalog.iter().enumerate().filter(|(_,f)|f["source"]==self.source) {
                        let [x,y,w,h]:[u32;4]=serde_json::from_value(f["rect"].clone()).unwrap_or_default();
                        let area=egui::Rect::from_min_size(hit.rect.min+egui::vec2(x as f32,y as f32)*zoom,egui::vec2(w as f32,h as f32)*zoom);
                        let stroke=if i==self.frame{egui::Stroke::new(2.,egui::Color32::YELLOW)}else{egui::Stroke::new(1.,egui::Color32::LIGHT_BLUE)};
                        ui.painter().rect_stroke(area,0.,stroke,egui::StrokeKind::Inside);
                        if hit.clicked() && hit.interact_pointer_pos().is_some_and(|pt|area.contains(pt)){self.frame=i;}
                    }
                }
                egui::ComboBox::from_label("Source frame").selected_text(p.catalog[self.frame]["id"].as_str().unwrap_or("")).show_ui(ui,|ui|for(i,f)in p.catalog.iter().enumerate(){ui.selectable_value(&mut self.frame,i,f["id"].as_str().unwrap_or(""));});
                if ui.button("Append selected frame").clicked(){frames.push(json!({"frame":p.catalog[self.frame]["id"]}));}
            }
            let len=frames.len();let mut remove=None;let mut swap=None;
            for (i,pick) in frames.iter_mut().enumerate(){ui.push_id(i,|ui|ui.horizontal_wrapped(|ui|{
                ui.label(pick["frame"].as_str().unwrap_or("Frame"));
                let mut ms=pick["duration_ms"].as_u64().unwrap_or_default();
                if ui.add(egui::DragValue::new(&mut ms).suffix(" ms (0 inherits)").range(0..=60000)).changed(){pick["duration_ms"]=if ms==0{Value::Null}else{json!(ms)};}
                if ui.add_enabled(i>0,egui::Button::new("Earlier")).clicked(){swap=Some((i,i-1));}
                if ui.add_enabled(i+1<len,egui::Button::new("Later")).clicked(){swap=Some((i,i+1));}
                if ui.small_button("Remove frame").clicked(){remove=Some(i);}
            }));}
            if let Some(i)=remove{frames.remove(i);}else if let Some((a,b))=swap{frames.swap(a,b);}
        });
    }
}
