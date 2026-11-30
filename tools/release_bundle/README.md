# Patina browser release bundles

This reference CLI packages a **trusted build directory** for transport and verifies the resulting bytes. It is operator tooling for the browser release milestone. The public creator-upload design admits typed content to a separate service, which selects the approved player. [Browser entry policy](../../docs/design/patina-web-entry.md)

## Pack and verify

Use Python 3.9 or later. From the engine repository root, build an existing example and run the following commands. Supply the actual build output directory if your Cargo target directory differs.

```text
cargo xtask web-build --example ui_audio --release
python tools/release_bundle/release_bundle.py pack --root target/web-dist/ui_audio --game-id patina-ui-audio --version 0.1.0 --entry index.html --output ui-audio-0.1.0.patina
python tools/release_bundle/release_bundle.py verify ui-audio-0.1.0.patina
```

Both commands print `SHA256 <hex>` on success. To compare a download with a digest obtained from trusted release metadata, run `verify FILE --expected-sha256 HEX`. Supply the actual 64 hexadecimal digits for `HEX`. Ordinary verification checks internal consistency. Authenticate whichever catalog supplies the expected digest before trusting it for distribution.

Keep the source directory stable during packing. The output parent must exist and the output must be outside that directory. Repeating the command with identical inputs succeeds when the same output already exists. A different existing release causes an error and keeps its existing bytes.

## Version 1 format

The `.patina` file is a standard uncompressed ZIP. Its first member is `patina.release.json`. It records `schema_version` (1), `game_id`, `version`, and one web target with a relative `entry` and a sorted list of files. Each file record has a relative `path`, byte `size` and lower-case `sha256`. Payloads follow in the same order under `web/`. The entry must be one of the files. Empty directories have no payload.

The writer uses UTF-8 canonical JSON, stable ordering, a fixed ZIP timestamp and fixed regular-file modes. Input creation times and enumeration order do not affect the output. Payloads are streamed and the verifier checks the exact member inventory. Use a normal local filesystem for packing; on POSIX, atomic publication uses a same-directory hard link. Serve the verified contents of `web/` using ordinary web MIME types, including `application/wasm` for Wasm.

Run the CLI regressions with `python -B tools/release_bundle/test_release_bundle.py -v`. They cover reproducibility, byte identity, Unicode names, retry behavior, input boundaries and a separately supplied archive digest. This tool does not sign software or determine whether its contents are authorized to run.
