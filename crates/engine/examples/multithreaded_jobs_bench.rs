#![forbid(unsafe_code)]
//! `T-23` Multithreaded Job Runtime verification & throughput benchmark:
//! 1. **Named Workload A (`ChunkLightmapAndNavBake`):** Bakes `256` `64×64` tile chunks (multi-pass
//!    distance-field & ambient-occlusion convolution) via `JobPool::par_map_ordered` and stages
//!    deterministic main-thread activation through `MainThreadQueue`.
//! 2. **Named Workload B (`SpeculativeHandlerTick`):** Evaluates `512` entity handlers (`SCRIPTING_DESIGN.md`
//!    speculative read/write model, including shared-door write conflicts) across `1`, `2`, `4`,
//!    and hardware-default workers, asserting **100% identical 64-bit FNV-1a checksum & state**.

use std::collections::{BTreeMap, BTreeSet};

use engine::core::web_time::Instant;
use engine::core::{
    AccessFootprint, JobCancelToken, JobPool, MainThreadQueue, Resources, StagedBatch,
    VersionedState, WasmThreadingCapability, World, execute_deterministic_handlers,
};

const CHUNK_COUNT: usize = 256;
const CHUNK_SIDE: usize = 64;
const CONV_PASSES: usize = 12;

fn bake_chunk_occlusion_and_nav(chunk_id: usize, cancel: &JobCancelToken) -> Result<u64, String> {
    let mut grid = vec![0u32; CHUNK_SIDE * CHUNK_SIDE];
    let mut scratch = vec![0u32; CHUNK_SIDE * CHUNK_SIDE];

    // Deterministic procedural obstacle + light seed per chunk
    for (idx, cell) in grid.iter_mut().enumerate() {
        let h = ((chunk_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            ^ ((idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
        *cell = ((h >> 24) & 0xFF) as u32;
    }

    for pass in 0..CONV_PASSES {
        if pass % 4 == 0 && cancel.is_cancelled() {
            return Err("chunk bake cancelled".to_owned());
        }
        for y in 0..CHUNK_SIDE {
            for x in 0..CHUNK_SIDE {
                let mut acc = grid[y * CHUNK_SIDE + x].wrapping_mul(4);
                if x > 0 {
                    acc = acc.wrapping_add(grid[y * CHUNK_SIDE + (x - 1)]);
                }
                if x + 1 < CHUNK_SIDE {
                    acc = acc.wrapping_add(grid[y * CHUNK_SIDE + (x + 1)]);
                }
                if y > 0 {
                    acc = acc.wrapping_add(grid[(y - 1) * CHUNK_SIDE + x]);
                }
                if y + 1 < CHUNK_SIDE {
                    acc = acc.wrapping_add(grid[(y + 1) * CHUNK_SIDE + x]);
                }
                scratch[y * CHUNK_SIDE + x] = (acc / 8) ^ ((pass as u32).wrapping_mul(17));
            }
        }
        std::mem::swap(&mut grid, &mut scratch);
    }

    // 64-bit FNV-1a digest of the baked chunk
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &v in &grid {
        for b in v.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Ok(hash)
}

#[derive(Clone)]
struct BenchHandler {
    id: u64,
    shared_door_conflict: bool,
}

fn run_suite_for_pool(
    label: &str,
    pool: &JobPool,
) -> (f64, u64, VersionedState, Vec<(usize, i64)>) {
    let chunk_ids: Vec<usize> = (0..CHUNK_COUNT).collect();
    let cancel = JobCancelToken::new();
    let main_queue = MainThreadQueue::new();

    let t0 = Instant::now();
    let chunk_digests = pool
        .par_map_ordered(&chunk_ids, &cancel, {
            let mq = main_queue.clone();
            move |idx, &cid, tok| {
                let digest = bake_chunk_occlusion_and_nav(cid, tok)?;
                mq.enqueue(tok.clone(), move |_w, res| {
                    if let Some(log_vec) = res.get_mut::<Vec<(usize, u64)>>() {
                        log_vec.push((idx, digest));
                    }
                });
                Ok(digest)
            }
        })
        .expect("chunk bake succeeded");

    // Drain staged main-thread activations in deterministic order!
    let mut world = World::new();
    let mut res = Resources::new();
    res.insert(Vec::<(usize, u64)>::with_capacity(CHUNK_COUNT));
    let drained = main_queue.drain_on_main_thread(&mut world, &mut res, usize::MAX);
    assert_eq!(drained, CHUNK_COUNT);

    // Speculative deterministic handler batch (512 handlers, every 16th touches shared door #42)
    let handlers: Vec<BenchHandler> = (0..512u64)
        .map(|i| BenchHandler {
            id: i,
            shared_door_conflict: i % 16 == 0,
        })
        .collect();
    let mut state = VersionedState::new();
    state.insert(42, 0);
    for i in 0..512u64 {
        state.insert(10_000 + i, (i as i64) * 5);
    }

    let report = execute_deterministic_handlers(
        pool,
        &mut state,
        &handlers,
        &cancel,
        |h| {
            if h.shared_door_conflict {
                AccessFootprint {
                    reads: BTreeSet::from([42, 10_000 + h.id]),
                    writes: BTreeSet::from([42, 10_000 + h.id]),
                    serial_only: false,
                }
            } else {
                AccessFootprint {
                    reads: BTreeSet::from([10_000 + h.id]),
                    writes: BTreeSet::from([10_000 + h.id]),
                    serial_only: false,
                }
            }
        },
        |_seq, h, st| {
            // Simulate non-trivial script/query arithmetic per entity
            let mut work = st.get(10_000 + h.id);
            for k in 1..=64i64 {
                work = work.wrapping_mul(6364136223846793005).wrapping_add(k);
            }
            let mut writes = BTreeMap::new();
            writes.insert(10_000 + h.id, work & 0xFFFF_FFFF);
            if h.shared_door_conflict {
                let next_door = st.get(42) + 1;
                writes.insert(42, next_door);
            }
            StagedBatch {
                writes,
                effects: vec![work & 0x7FFF],
            }
        },
    )
    .expect("speculative handlers succeeded");

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut combined_digest: u64 = 0xcbf2_9ce4_8422_2325;
    for &d in &chunk_digests {
        combined_digest ^= d;
        combined_digest = combined_digest.wrapping_mul(0x0100_0000_01b3);
    }

    println!(
        "{label:<26} | workers={:<2} (seen_threads={:<2}) | time={:>7.2} ms | replays={:<2} | digest=0x{combined_digest:016x}",
        pool.worker_count(),
        pool.active_worker_thread_ids_count(),
        elapsed_ms,
        report.conflict_replays,
    );

    (elapsed_ms, combined_digest, state, report.committed_effects)
}

fn main() {
    let wasm_cap = WasmThreadingCapability::current();
    println!(
        "=== Patina Multithreaded Job Runtime Benchmark (T-23) ===\n\
         Workload: {CHUNK_COUNT} chunks ({CHUNK_SIDE}x{CHUNK_SIDE}, {CONV_PASSES} passes) + 512 speculative handlers + MainThreadQueue drain\n\
         Browser posture: is_wasm={}, shared_memory_active={}, required_headers={:?}\n",
        wasm_cap.is_wasm,
        wasm_cap.shared_memory_workers_active,
        wasm_cap.required_isolation_headers
    );

    let ref_pool = JobPool::single_worker_reference();
    let pool_2 = JobPool::with_workers(2, 4096);
    let pool_4 = JobPool::with_workers(4, 4096);
    let pool_hw = JobPool::new_default();

    let (ms_1, dig_1, st_1, eff_1) = run_suite_for_pool("1-Worker Reference", &ref_pool);
    let (ms_2, dig_2, st_2, eff_2) = run_suite_for_pool("2-Worker Pool", &pool_2);
    let (ms_4, dig_4, st_4, eff_4) = run_suite_for_pool("4-Worker Pool", &pool_4);
    let (ms_hw, dig_hw, st_hw, eff_hw) = run_suite_for_pool("Hardware Default Pool", &pool_hw);

    assert_eq!(
        dig_1, dig_2,
        "2-worker chunk digest diverged from 1-worker reference!"
    );
    assert_eq!(
        dig_1, dig_4,
        "4-worker chunk digest diverged from 1-worker reference!"
    );
    assert_eq!(
        dig_1, dig_hw,
        "HW-worker chunk digest diverged from 1-worker reference!"
    );
    assert_eq!(st_1, st_2);
    assert_eq!(st_1, st_4);
    assert_eq!(st_1, st_hw);
    assert_eq!(eff_1, eff_2);
    assert_eq!(eff_1, eff_4);
    assert_eq!(eff_1, eff_hw);

    println!(
        "\nVERIFIED: 100% bit-identical chunk digest (0x{dig_1:016x}), VersionedState, and 512-handler trace across all worker counts!\n\
         Speedups vs 1-Worker Reference ({ms_1:.2} ms): 2w={:.2}x ({ms_2:.2} ms), 4w={:.2}x ({ms_4:.2} ms), {}w={:.2}x ({ms_hw:.2} ms)",
        ms_1 / ms_2.max(0.001),
        ms_1 / ms_4.max(0.001),
        pool_hw.worker_count(),
        ms_1 / ms_hw.max(0.001),
    );
}
