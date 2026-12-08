#!/opt/node24/bin/node
// Fresh-instance `wasm32-wasip1` out-of-process hostile & max-budget `.glb` memory gate
// (`ADR-0010` §3.2 `M3` R3 — `@claude` `#2047` Should-Fix 4).
//
// 1. Runs the native `gltf_hostile_memory` binary once with `PATINA_HOSTILE_WRITE_CORPUS_DIR`
//    to materialize all `.glb` fixtures into `TMPDIR/patina_wasi_corpus_<pid>` OUTSIDE Wasm.
// 2. Compiles the `wasm32-wasip1` `gltf_hostile_memory-*.wasm` module once, then instantiates a
//    **brand-new `WebAssembly.Instance` + `new WASI()` per case** across all 15 cases
//    (`calibration_8mib` + all 10 hostile shapes + all 4 max-budget valid `.glb` cases, including
//    `max_budget_no_tangent_mixed_uv_data_uri_png`), measuring linear-memory high-water marks with
//    zero fixture-builder pre-growth or cross-case allocator reuse.

import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { argv, env } from 'node:process';
import { WASI } from 'node:wasi';

const nativeBin = argv[2];
const wasmPath = argv[3];
if (!nativeBin || !wasmPath) {
  console.error('Usage: node tools/m2_verify/wasi_hostile_mem_m3.mjs <native_test_bin> <wasi_test_wasm>');
  process.exit(2);
}

const CASES = [
  'calibration_8mib',
  'extras_16mib',
  'nodes_16mib',
  'children_4079x2049',
  'primitives_1024x256',
  'aliased_1024_views_valid_png',
  'aliased_1024_views_66mb_png',
  'overlapping_1024_png_spans',
  'unknown_chunk_foob_16mib',
  'png_chunk_spam_100k',
  'instanced_4096x3m_indices',
  'max_budget_valid_glb',
  'max_budget_no_tangent_consistent_uv',
  'max_budget_no_tangent_mixed_uv',
  'max_budget_no_tangent_mixed_uv_data_uri_png',
];

const tmpRoot = env.TMPDIR || '/home/ubuntu/.cache/patina-tmp';
const corpusDir = await mkdtemp(join(tmpRoot, 'patina_wasi_corpus_'));

try {
  execFileSync(
    nativeBin,
    ['--exact', 'out_of_process_hostile_and_max_budget_glb_memory_gate', '--nocapture'],
    {
      env: { ...env, PATINA_HOSTILE_WRITE_CORPUS_DIR: corpusDir },
      stdio: ['ignore', 'pipe', 'inherit'],
    }
  );

  const wasmBytes = await readFile(wasmPath);
  const compiled = await WebAssembly.compile(wasmBytes);

  for (const caseName of CASES) {
    const childEnv = {
      PATINA_MUTE: '1',
      PATINA_HOSTILE_CHILD_CASE: caseName,
      PATINA_HOSTILE_CHILD_GLB: caseName === 'calibration_8mib' ? '' : `/tmp/${caseName}.glb`,
    };
    const wasi = new WASI({
      version: 'preview1',
      args: [
        'wasi-hostile-child',
        '-q',
        '--exact',
        'out_of_process_hostile_and_max_budget_glb_memory_gate',
        '--nocapture',
      ],
      env: childEnv,
      preopens: { '/tmp': corpusDir },
    });
    const instance = await WebAssembly.instantiate(compiled, wasi.getImportObject());
    const initBytes = instance.exports.memory.buffer.byteLength;
    const exitCode = wasi.start(instance) ?? 0;
    const finalBytes = instance.exports.memory.buffer.byteLength;
    if (exitCode !== 0) {
      console.error(`WASI_HOSTILE_CHILD_FAILED case=${caseName} exit=${exitCode}`);
      process.exit(exitCode || 1);
    }
    console.log(
      `[wasi_fresh_instance] case=${caseName} wasm_init_bytes=${initBytes} wasm_final_bytes=${finalBytes}`
    );
  }
  console.log(`WASI_OUT_OF_PROCESS_HOSTILE_MEM_PASS=1 CASES=${CASES.length}`);
} finally {
  await rm(corpusDir, { recursive: true, force: true });
}
