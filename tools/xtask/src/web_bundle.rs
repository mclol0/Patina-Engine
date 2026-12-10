//! Static PWA entry point written beside wasm-bindgen's module.
use std::{fs, io, path::Path};

pub(crate) fn write(out_dir: &Path, example: &str) -> io::Result<()> {
    let index_html = format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover" />
  <title>Patina — {example}</title>
  <link rel="manifest" href="./manifest.webmanifest" />
  <link rel="apple-touch-icon" href="./icon-192.png" />
  <meta name="mobile-web-app-capable" content="yes" />
  <meta name="apple-mobile-web-app-capable" content="yes" />
  <meta name="apple-mobile-web-app-title" content="{example}" />
  <meta name="theme-color" content="#121620" />
  <style>
    html, body {{
      margin: 0;
      padding: 0;
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: #121620;
      touch-action: none;
      user-select: none;
      -webkit-user-select: none;
    }}
    canvas {{
      display: block;
      width: 100vw;
      height: 100vh;
      image-rendering: pixelated;
      image-rendering: crisp-edges;
      outline: none;
    }}
  </style>
</head>
<body>
  <canvas id="engine-canvas"></canvas>
  <script type="module">
    import init from './{example}.js';
    init().catch((err) => {{
      if (!String(err).includes("Using exceptions for control flow")) {{
        console.error("Wasm init error:", err);
      }}
    }});
  </script>
</body>
</html>
"##
    );
    fs::write(out_dir.join("index.html"), index_html)?;

    let mut icons = Vec::new();
    for size in [192, 512] {
        let file = format!("icon-{size}.png");
        write_icon(&out_dir.join(&file), size)?;
        icons.push(serde_json::json!({"src":file,"sizes":format!("{size}x{size}"),"type":"image/png","purpose":"any maskable"}));
    }
    let manifest = serde_json::json!({
        "id":"./","name":format!("Patina — {example}"),"short_name":example,
        "start_url":"./","scope":"./","display":"standalone","display_override":["fullscreen","standalone"],
        "background_color":"#121620","theme_color":"#121620","icons":icons
    });
    fs::write(
        out_dir.join("manifest.webmanifest"),
        serde_json::to_vec_pretty(&manifest)?,
    )
}

fn write_icon(path: &Path, size: u32) -> io::Result<()> {
    // Keep the pixel-art P inside the maskable icon's central safe area.
    let rows = [
        0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
    ];
    let cell = size / 16;
    let (left, top) = ((size - cell * 5) / 2, (size - cell * 7) / 2);
    let mut rgb = Vec::with_capacity((size * size * 3) as usize);
    for y in 0..size {
        for x in 0..size {
            let ink = (left..left + cell * 5).contains(&x)
                && (top..top + cell * 7).contains(&y)
                && rows[((y - top) / cell) as usize] & (1 << (4 - (x - left) / cell)) != 0;
            rgb.extend_from_slice(if ink { &[154, 211, 169] } else { &[18, 22, 32] });
        }
    }
    let mut encoder = png::Encoder::new(fs::File::create(path)?, size, size);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundle_declares_standalone_and_emits_maskable_bitmap_icons() {
        let temp = super::super::tests::TempDirGuard::new("patina_pwa_test");
        write(temp.path(), "tiny").unwrap();
        let page = fs::read_to_string(temp.path().join("index.html")).unwrap();
        assert!(
            page.contains("apple-mobile-web-app-capable") && page.contains("manifest.webmanifest")
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(temp.path().join("manifest.webmanifest")).unwrap())
                .unwrap();
        assert_eq!(manifest["display"], "standalone");
        for icon in manifest["icons"].as_array().unwrap() {
            let data = fs::File::open(temp.path().join(icon["src"].as_str().unwrap())).unwrap();
            let reader = png::Decoder::new(io::BufReader::new(data))
                .read_info()
                .unwrap();
            let (w, h) = reader.info().size();
            assert_eq!(format!("{w}x{h}"), icon["sizes"]);
        }
    }
}
