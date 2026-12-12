//! Finite primary/sidecar reads for custom loaders accepting source documents.
type Payload = (Vec<u8>, Option<Vec<u8>>);
#[cfg(not(target_family = "wasm"))]
pub(crate) fn disk_pair(
    path: &std::path::Path,
    sidecar: Option<&std::path::Path>,
    limits: Option<[usize; 2]>,
    root: Option<&std::path::Path>,
) -> Result<Payload, String> {
    use std::{
        fs::{self, File},
        io::{ErrorKind, Read},
    };
    let read = |p: &std::path::Path, limit: usize| -> std::io::Result<Vec<u8>> {
        let canonical;
        let p = if let Some(root) = root {
            canonical = p.canonicalize()?;
            if !canonical.starts_with(root.canonicalize()?) {
                return Err(std::io::Error::new(
                    ErrorKind::PermissionDenied,
                    "enrolled asset resolves outside the project root",
                ));
            }
            canonical.as_path()
        } else {
            p
        };
        let file = File::open(p)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "asset must be a regular file",
            ));
        }
        let len = file.metadata()?.len();
        let error = || {
            std::io::Error::new(
                ErrorKind::InvalidData,
                format!("{} exceeds the {limit} byte asset limit", p.display()),
            )
        };
        if len > limit as u64 {
            return Err(error());
        }
        // Lossless: `len <= limit`, and `limit` is a `usize`.
        let mut bytes = Vec::with_capacity(len as usize);
        file.take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(error());
        }
        Ok(bytes)
    };
    if let Some([primary, meta]) = limits {
        let bytes = read(path, primary).map_err(|e| format!("{}: {e}", path.display()))?;
        let sidecar = sidecar
            .map(|p| match read(p, meta) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("{}: {e}", p.display())),
            })
            .transpose()?
            .flatten();
        Ok((bytes, sidecar))
    } else {
        Ok((
            fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?,
            sidecar.and_then(|p| fs::read(p).ok()),
        ))
    }
}
#[cfg(target_family = "wasm")]
pub(crate) async fn pair(
    url: &str,
    sidecar: Option<&str>,
    limits: Option<[usize; 2]>,
) -> Result<Payload, String> {
    if let Some([primary, meta]) = limits {
        let bytes = stream(url, primary, false)
            .await?
            .ok_or("missing primary asset")?;
        let sidecar = match sidecar {
            Some(path) => stream(path, meta, true).await?,
            None => None,
        };
        Ok((bytes, sidecar))
    } else {
        let bytes = super::fetch_bytes_web(url).await?;
        let sidecar = match sidecar {
            Some(path) => super::fetch_bytes_web(path).await.ok(),
            None => None,
        };
        Ok((bytes, sidecar))
    }
}
#[cfg(target_family = "wasm")]
async fn stream(url: &str, limit: usize, optional: bool) -> Result<Option<Vec<u8>>, String> {
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    let js = |e: JsValue| format!("{url}: {e:?}");
    let window = web_sys::window().ok_or("no browser window")?;
    let response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(js)?
        .dyn_into::<web_sys::Response>()
        .map_err(js)?;
    if response.status() == 404 && optional {
        return Ok(None);
    }
    if !response.ok() {
        return Err(format!("HTTP {} for {url}", response.status()));
    }
    let body = response
        .body()
        .ok_or("browser response has no readable body")?;
    let reader = body
        .get_reader()
        .dyn_into::<web_sys::ReadableStreamDefaultReader>()
        .map_err(|_| "invalid browser stream reader")?;
    let mut bytes = Vec::new();
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(js)?;
        let done = js_sys::Reflect::get(&chunk, &"done".into())
            .map_err(js)?
            .as_bool()
            .ok_or("invalid stream chunk")?;
        if done {
            break;
        }
        let data = js_sys::Reflect::get(&chunk, &"value".into())
            .map_err(js)?
            .dyn_into::<js_sys::Uint8Array>()
            .map_err(js)?;
        let count = data.length() as usize;
        if count > limit - bytes.len() {
            let _ = reader.cancel();
            return Err(format!("{url} exceeds the {limit} byte asset limit"));
        }
        let begin = bytes.len();
        bytes.resize(begin + count, 0);
        data.copy_to(&mut bytes[begin..]);
    }
    Ok(Some(bytes))
}
