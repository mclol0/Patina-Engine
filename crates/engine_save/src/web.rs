use crate::{Generation, MAX_SAVE_BYTES, SaveError, SaveSlot, SlotCopies, StorageBackend};
use js_sys::{Array, Uint8Array};
use wasm_bindgen::{JsCast, prelude::*};

#[wasm_bindgen(module = "/src/indexeddb.js")]
extern "C" {
    #[wasm_bindgen(catch,js_name=listSlots)]
    async fn list_slots(namespace: &str) -> Result<Array, JsValue>;
    #[wasm_bindgen(catch,js_name=readSlot)]
    async fn read_slot(namespace: &str, key: &str) -> Result<Array, JsValue>;
    #[wasm_bindgen(catch,js_name=commitSlot)]
    async fn commit_slot(
        namespace: &str,
        key: &str,
        expected: Option<Uint8Array>,
        backup: Option<Uint8Array>,
        replacement: Uint8Array,
        rotate: bool,
    ) -> Result<JsValue, JsValue>;
}
fn error(e: JsValue) -> SaveError {
    let message = e
        .dyn_ref::<js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"));
    if message == "PATINA_SLOT_CONFLICT" {
        SaveError::Conflict
    } else {
        SaveError::Storage(message)
    }
}
fn read_copy(value: JsValue, kind: Generation, copies: &mut SlotCopies) -> Result<(), SaveError> {
    if value.is_null() {
        return Ok(());
    }
    let array = value
        .dyn_into::<Uint8Array>()
        .map_err(|_| SaveError::Format("IndexedDB slot must contain a byte array".into()))?;
    let len = u64::from(array.byte_length());
    if len > MAX_SAVE_BYTES {
        copies.oversized.insert(kind, len);
    } else {
        match kind {
            Generation::Primary => copies.primary = Some(array.to_vec()),
            Generation::Backup => copies.backup = Some(array.to_vec()),
        }
    }
    Ok(())
}
/// Atomic IndexedDB store for one game on the current origin. Confirmations await transaction
/// completion so the page can reload immediately after `.save(...).await` succeeds.
pub struct IndexedDbSlots {
    namespace: String,
}
impl IndexedDbSlots {
    pub fn open(namespace: impl Into<String>) -> Result<Self, SaveError> {
        let namespace = namespace.into();
        if namespace.trim().is_empty() || namespace.len() > 128 {
            return Err(SaveError::Format("invalid game namespace".into()));
        }
        Ok(Self { namespace })
    }
}
impl StorageBackend for IndexedDbSlots {
    async fn list(&self) -> Result<Vec<SaveSlot>, SaveError> {
        list_slots(&self.namespace)
            .await
            .map_err(error)?
            .iter()
            .map(|key| {
                SaveSlot::new(
                    key.as_string()
                        .ok_or_else(|| SaveError::Format("invalid stored slot name".into()))?,
                )
            })
            .collect()
    }
    async fn read(&self, slot: &SaveSlot) -> Result<SlotCopies, SaveError> {
        let copies = read_slot(&self.namespace, slot.as_str())
            .await
            .map_err(error)?;
        let mut out = SlotCopies::default();
        read_copy(copies.get(0), Generation::Primary, &mut out)?;
        read_copy(copies.get(1), Generation::Backup, &mut out)?;
        Ok(out)
    }
    async fn commit(
        &self,
        slot: &SaveSlot,
        observed: &SlotCopies,
        replacement: &[u8],
        rotate: bool,
    ) -> Result<(), SaveError> {
        observed.comparable()?;
        if u64::try_from(replacement.len()).unwrap_or(u64::MAX) > MAX_SAVE_BYTES {
            return Err(SaveError::Format("slot exceeds size limit".into()));
        }
        commit_slot(
            &self.namespace,
            slot.as_str(),
            observed.primary.as_deref().map(Uint8Array::from),
            observed.backup.as_deref().map(Uint8Array::from),
            Uint8Array::from(replacement),
            rotate,
        )
        .await
        .map_err(error)?;
        Ok(())
    }
}
