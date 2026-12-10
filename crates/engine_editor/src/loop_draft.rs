//! Small per-tab loop edits. Decoded PCM lives only in the visible preview.
pub(crate) struct LoopDraft {
    pub range: [u64; 2],
    saved: [u64; 2],
    #[cfg(not(target_arch = "wasm32"))]
    frames: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub original: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    sidecar: std::path::PathBuf,
}
impl LoopDraft {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(
        range: [u64; 2],
        frames: u64,
        original: Option<String>,
        sidecar: std::path::PathBuf,
    ) -> Self {
        Self {
            range,
            saved: range,
            frames,
            original,
            sidecar,
        }
    }
    pub fn dirty(&self) -> bool {
        self.range != self.saved
    }
    pub fn discard(&mut self) {
        self.range = self.saved;
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn validate(&self) -> Result<(), String> {
        if self.range[0] < self.range[1] && self.range[1] <= self.frames {
            Ok(())
        } else {
            Err("Choose a positive loop within the track".into())
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&mut self) -> Result<(), String> {
        use std::io::Write;
        self.validate()?;
        if read_optional(&self.sidecar)? != self.original {
            return Err("Audio metadata changed on disk. Reopen the tab to reload it.".into());
        }
        let mut meta: serde_json::Value =
            serde_json::from_str(self.original.as_deref().unwrap_or("{}"))
                .map_err(|e| e.to_string())?;
        let obj = meta
            .as_object_mut()
            .ok_or("Expected an audio metadata object")?;
        obj.remove("loop_start_secs");
        obj.remove("loop_end_secs");
        obj.insert("loop_start_samples".into(), self.range[0].into());
        obj.insert("loop_end_samples".into(), self.range[1].into());
        let json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
        engine_scene::document::write_replacement(&self.sidecar, |writer| {
            writer.write_all(json.as_bytes())
        })
        .map_err(|e| e.to_string())?;
        self.original = Some(json);
        self.saved = self.range;
        Ok(())
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_optional(path: &std::path::Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
