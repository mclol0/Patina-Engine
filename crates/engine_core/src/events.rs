//! Typed double-buffered event bus, exact-once `EventReader<T>`, and network/replay
//! sequence & ID deduplication (`SequencedEvent<T>`, `SeqDeduper`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

/// Authoritative fixed-simulation tick identifier.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct SimTick(pub u64);

/// Strictly monotonic per-session event sequence number (starts at `1`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct EventSeq(pub u64);

/// Envelope pairing any game/presentation event `T` with deterministic `seq` and `tick`
/// metadata as defined in `engine-core-contracts-v1` and `hooks-tallgrass-v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequencedEvent<T> {
    /// Strictly increasing per-session sequence ID (`>= 1`).
    pub seq: u64,
    /// Fixed-timestep simulation tick when emitted.
    pub tick: u64,
    /// Domain or engine event payload.
    pub payload: T,
}

impl<T> SequencedEvent<T> {
    /// Wraps `payload` with `seq` and `tick`.
    pub const fn new(seq: u64, tick: u64, payload: T) -> Self {
        Self { seq, tick, payload }
    }
}

/// Monotonic generator for outgoing `SequencedEvent<T>` values.
#[derive(Debug, Clone, Default)]
pub struct EventSeqGenerator {
    next_seq: u64,
}

impl EventSeqGenerator {
    /// Creates a generator whose first emitted sequence number is `1`.
    pub const fn new() -> Self {
        Self { next_seq: 1 }
    }

    /// Allocates the next `seq` and wraps `payload` with `tick`.
    pub fn wrap<T>(&mut self, tick: u64, payload: T) -> SequencedEvent<T> {
        if self.next_seq == 0 {
            self.next_seq = 1;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        SequencedEvent { seq, tick, payload }
    }
}

/// Deduplicates incoming network/presentation sequence numbers (`seq: u64`) AND
/// domain-scoped unique IDs (such as `encounter_id` or `battle_id`) so replayed packets
/// or reconnect resends are guaranteed idempotent no-ops.
#[derive(Debug, Clone)]
pub struct SeqDeduper {
    max_seq: u64,
    /// Sliding 64-entry bitset below `max_seq` plus bounded set for wider out-of-order windows.
    recent_window_bits: u64,
    older_seen: HashSet<u64>,
    older_order: VecDeque<u64>,
    max_tracked_seqs: usize,
    namespaced_ids: HashMap<&'static str, BoundedIdSet>,
}

#[derive(Debug, Clone)]
struct BoundedIdSet {
    set: HashSet<u64>,
    order: VecDeque<u64>,
    capacity: usize,
}

impl BoundedIdSet {
    fn new(capacity: usize) -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
            capacity: capacity.max(64),
        }
    }

    fn insert(&mut self, id: u64) -> bool {
        if !self.set.insert(id) {
            return false;
        }
        self.order.push_back(id);
        while self.order.len() > self.capacity {
            if let Some(evicted) = self.order.pop_front() {
                self.set.remove(&evicted);
            }
        }
        true
    }
}

impl Default for SeqDeduper {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl SeqDeduper {
    /// Creates a deduper retaining at least `max_tracked_seqs` historical IDs.
    pub fn new(max_tracked_seqs: usize) -> Self {
        Self {
            max_seq: 0,
            recent_window_bits: 0,
            older_seen: HashSet::new(),
            older_order: VecDeque::new(),
            max_tracked_seqs: max_tracked_seqs.max(128),
            namespaced_ids: HashMap::new(),
        }
    }

    /// Returns `true` the FIRST time `seq` (`> 0`) is seen, and `false` on any duplicate.
    pub fn accept_seq(&mut self, seq: u64) -> bool {
        if seq == 0 {
            return false;
        }
        if self.max_seq == 0 {
            self.max_seq = seq;
            self.recent_window_bits = 1;
            return true;
        }
        if seq == self.max_seq {
            return false;
        }
        if seq > self.max_seq {
            let shift = seq - self.max_seq;
            // Push displaced bits from the 64-bit window into `older_seen` so wider windows stay exact.
            for bit in 0..64u64 {
                if (self.recent_window_bits & (1u64 << bit)) != 0 {
                    let old_seq = self.max_seq - bit;
                    if seq - old_seq >= 64 {
                        self.record_older(old_seq);
                    }
                }
            }
            if shift < 64 {
                self.recent_window_bits = (self.recent_window_bits << shift) | 1;
            } else {
                self.recent_window_bits = 1;
            }
            self.max_seq = seq;
            return true;
        }

        let diff = self.max_seq - seq;
        if diff < 64 {
            let mask = 1u64 << diff;
            if (self.recent_window_bits & mask) != 0 {
                return false;
            }
            self.recent_window_bits |= mask;
            true
        } else {
            if self.older_seen.contains(&seq) {
                return false;
            }
            if seq + (self.max_tracked_seqs as u64) < self.max_seq {
                // Ancient seq below retention horizon: reject to guarantee monotonic safety.
                return false;
            }
            self.record_older(seq);
            true
        }
    }

    /// Returns `true` the FIRST time `(namespace, id)` is observed (e.g. `("encounter", encounter_id)`),
    /// and `false` on any replay — even if delivered under a brand-new `seq` after battle completion!
    pub fn accept_id(&mut self, namespace: &'static str, id: u64) -> bool {
        let cap = self.max_tracked_seqs;
        self.namespaced_ids
            .entry(namespace)
            .or_insert_with(|| BoundedIdSet::new(cap))
            .insert(id)
    }

    fn record_older(&mut self, seq: u64) {
        if self.older_seen.insert(seq) {
            self.older_order.push_back(seq);
            while self.older_order.len() > self.max_tracked_seqs {
                if let Some(old) = self.older_order.pop_front() {
                    self.older_seen.remove(&old);
                }
            }
        }
    }
}

#[derive(Debug)]
struct IndexedEvent<T> {
    index: u64,
    event: T,
}

/// Double-buffered typed event queue stored in `Resources`.
///
/// Events stay live across one full `update_buffers()` boundary so systems running in
/// `FixedUpdate`, `Update`, `Extract`, or `Render` never miss events emitted earlier.
#[derive(Debug)]
pub struct Events<T: Send + Sync + 'static> {
    previous: Vec<IndexedEvent<T>>,
    current: Vec<IndexedEvent<T>>,
    next_index: u64,
}

impl<T: Send + Sync + 'static> Default for Events<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + Sync + 'static> Events<T> {
    /// Creates an empty double-buffered event channel.
    pub const fn new() -> Self {
        Self {
            previous: Vec::new(),
            current: Vec::new(),
            next_index: 1,
        }
    }

    /// Appends `event` to the current frame buffer and returns its monotonic index.
    pub fn send(&mut self, event: T) -> u64 {
        let index = self.next_index;
        self.next_index += 1;
        self.current.push(IndexedEvent { index, event });
        index
    }

    /// Rotates frame buffers (`previous <- current`, `current` cleared). Called automatically in `Stage::Last`.
    pub fn update_buffers(&mut self) {
        self.previous.clear();
        std::mem::swap(&mut self.previous, &mut self.current);
    }

    /// Iterates events emitted during the current frame only.
    pub fn iter_current(&self) -> impl Iterator<Item = &T> {
        self.current.iter().map(|e| &e.event)
    }

    /// Iterates all live events across `previous` and `current` buffers in emission order.
    pub fn iter_all_live(&self) -> impl Iterator<Item = &T> {
        self.previous
            .iter()
            .chain(self.current.iter())
            .map(|e| &e.event)
    }

    /// Creates a new `EventReader<T>` positioned to read all currently live and future events.
    pub fn reader(&self) -> EventReader<T> {
        EventReader::default()
    }

    /// Total live events across both buffers.
    pub fn len(&self) -> usize {
        self.previous.len() + self.current.len()
    }

    /// Returns `true` if both buffers are empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Per-consumer cursor guaranteeing exact-once reading from `Events<T>` across variable frame rates.
#[derive(Debug)]
pub struct EventReader<T> {
    last_read_index: u64,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Default for EventReader<T> {
    fn default() -> Self {
        Self {
            last_read_index: 0,
            _marker: PhantomData,
        }
    }
}

impl<T> Clone for EventReader<T> {
    fn clone(&self) -> Self {
        Self {
            last_read_index: self.last_read_index,
            _marker: PhantomData,
        }
    }
}

impl<T: Send + Sync + 'static> EventReader<T> {
    /// Yields every event in `events` not yet seen by this reader and advances its cursor.
    pub fn read<'a>(&mut self, events: &'a Events<T>) -> impl Iterator<Item = &'a T> {
        let start_after = self.last_read_index;
        let newest = events
            .current
            .last()
            .or_else(|| events.previous.last())
            .map(|e| e.index)
            .unwrap_or(start_after);
        self.last_read_index = newest.max(start_after);

        events
            .previous
            .iter()
            .chain(events.current.iter())
            .filter(move |item| item.index > start_after)
            .map(|item| &item.event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_reader_reads_each_event_once_across_buffer_swaps() {
        let mut bus = Events::<u32>::new();
        let mut reader = bus.reader();

        bus.send(10);
        bus.send(20);
        assert_eq!(reader.read(&bus).copied().collect::<Vec<_>>(), vec![10, 20]);
        assert!(reader.read(&bus).next().is_none());

        bus.update_buffers();
        bus.send(30);
        // Reader sees only 30 even though 10 & 20 are still in `previous` for slower readers!
        assert_eq!(reader.read(&bus).copied().collect::<Vec<_>>(), vec![30]);

        let mut late_reader = EventReader::default();
        assert_eq!(
            late_reader.read(&bus).copied().collect::<Vec<_>>(),
            vec![10, 20, 30]
        );
    }

    #[test]
    fn seq_deduper_rejects_replays_and_duplicate_encounter_ids() {
        let mut dedup = SeqDeduper::new(512);
        assert!(dedup.accept_seq(1));
        assert!(dedup.accept_seq(2));
        assert!(!dedup.accept_seq(1));
        assert!(!dedup.accept_seq(2));
        // Out-of-order arrival:
        assert!(dedup.accept_seq(5));
        assert!(dedup.accept_seq(3));
        assert!(!dedup.accept_seq(3));

        // Domain ID dedup (e.g. same encounter_id delivered under two distinct seqs):
        assert!(dedup.accept_id("encounter", 9001));
        assert!(!dedup.accept_id("encounter", 9001));
        assert!(dedup.accept_id("battle", 9001));
    }
}
