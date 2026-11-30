//! Cross-platform local key-value settings storage (JSON file on desktop, `localStorage` on web).
//! Authoritative game saves live on the server; this stores client preferences (audio volume,
//! keybinds, reduced-motion, window/scaling mode).

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

/// Errors raised during local settings persistence.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Serialization or deserialization error.
    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),
    /// Filesystem or browser `localStorage` failure.
    #[error("Storage I/O error: {0}")]
    Io(String),
}

/// Key-value settings store namespaced by `app_namespace`.
#[derive(Debug)]
pub struct LocalStorage {
    namespace: String,
    cache: HashMap<String, String>,
    #[cfg(not(target_arch = "wasm32"))]
    file_path: Option<PathBuf>,
}

impl LocalStorage {
    /// Opens or initializes local storage under `namespace` (e.g. `"engine_settings"`).
    pub fn new(namespace: impl Into<String>) -> Self {
        let namespace = namespace.into();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = default_settings_path(&namespace);
            let cache = path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
                .unwrap_or_default();
            Self {
                namespace,
                cache,
                file_path: path,
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            Self {
                namespace,
                cache: HashMap::new(),
            }
        }
    }

    /// Creates an in-memory-only store for deterministic unit tests.
    pub fn in_memory(namespace: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            cache: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            file_path: None,
        }
    }

    /// Reads and deserializes a typed setting under `key`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        #[cfg(target_arch = "wasm32")]
        if let Some(raw) = web_storage_get(&self.scoped_key(key)) {
            return Ok(Some(serde_json::from_str(&raw)?));
        }

        match self.cache.get(key) {
            Some(raw) => Ok(Some(serde_json::from_str(raw)?)),
            None => Ok(None),
        }
    }

    /// Serializes and persists `value` under `key`.
    pub fn set<T: Serialize>(&mut self, key: &str, value: &T) -> Result<(), StorageError> {
        let raw = serde_json::to_string(value)?;
        self.cache.insert(key.to_owned(), raw.clone());

        #[cfg(target_arch = "wasm32")]
        {
            web_storage_set(&self.scoped_key(key), &raw)?;
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = &self.file_path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
            }
            let all_json = serde_json::to_string_pretty(&self.cache)?;
            std::fs::write(path, all_json).map_err(|e| StorageError::Io(e.to_string()))?;
        }

        Ok(())
    }

    /// Removes `key` from storage.
    pub fn remove(&mut self, key: &str) -> Result<(), StorageError> {
        self.cache.remove(key);

        #[cfg(target_arch = "wasm32")]
        {
            web_storage_remove(&self.scoped_key(key))?;
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = &self.file_path
            && path.exists()
        {
            let all_json = serde_json::to_string_pretty(&self.cache)?;
            std::fs::write(path, all_json).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        Ok(())
    }

    /// Namespace string used by this store.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    #[cfg(target_arch = "wasm32")]
    fn scoped_key(&self, key: &str) -> String {
        format!("{}:{}", self.namespace, key)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn default_settings_path(namespace: &str) -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    let safe_ns: String = namespace
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(base.join(&safe_ns).join("settings.json"))
}

#[cfg(target_arch = "wasm32")]
fn web_storage_get(scoped_key: &str) -> Option<String> {
    let window = web_sys::window()?;
    let storage = window.local_storage().ok().flatten()?;
    storage.get_item(scoped_key).ok().flatten()
}

#[cfg(target_arch = "wasm32")]
fn web_storage_set(scoped_key: &str, value: &str) -> Result<(), StorageError> {
    let window = web_sys::window().ok_or_else(|| StorageError::Io("no browser window".into()))?;
    let storage = window
        .local_storage()
        .map_err(|e| StorageError::Io(format!("{e:?}")))?
        .ok_or_else(|| StorageError::Io("localStorage unavailable".into()))?;
    storage
        .set_item(scoped_key, value)
        .map_err(|e| StorageError::Io(format!("{e:?}")))
}

#[cfg(target_arch = "wasm32")]
fn web_storage_remove(scoped_key: &str) -> Result<(), StorageError> {
    if let Some(window) = web_sys::window()
        && let Ok(Some(storage)) = window.local_storage()
    {
        let _ = storage.remove_item(scoped_key);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_storage_roundtrips_typed_values() {
        let mut store = LocalStorage::in_memory("test_ns");
        store.set("master_volume", &0.85_f32).unwrap();
        store.set("reduced_motion", &true).unwrap();

        assert_eq!(store.get::<f32>("master_volume").unwrap(), Some(0.85));
        assert_eq!(store.get::<bool>("reduced_motion").unwrap(), Some(true));
        store.remove("master_volume").unwrap();
        assert_eq!(store.get::<f32>("master_volume").unwrap(), None);
    }
}
