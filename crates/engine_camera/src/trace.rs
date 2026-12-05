//! Quantized, text-stable pose traces (compared across frame pacings, platforms and replays).

use std::collections::VecDeque;
use std::fmt::{self, Write as _};

use glam::IVec2;
use serde::{Deserialize, Serialize};

use crate::pose::CameraPose;

/// One traced tick: the centre on the 1/256 grid, the shake, the zoom steps and the top shot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraceRecord {
    /// Fixed tick.
    pub tick: u64,
    /// `round(center · 256)` per axis.
    pub center_256: IVec2,
    /// Shake in quanta.
    pub shake: IVec2,
    /// Zoom steps.
    pub zoom_steps: u32,
    /// Top shot id.
    pub shot: Option<u32>,
}

impl TraceRecord {
    /// The record of `pose` at `tick`.
    pub fn from_pose(tick: u64, pose: &CameraPose) -> Self {
        Self {
            tick,
            center_256: IVec2::new(
                (pose.center.x * 256.0).round() as i32,
                (pose.center.y * 256.0).round() as i32,
            ),
            shake: pose.shake,
            zoom_steps: pose.zoom_steps,
            shot: pose.shot.map(|s| s.0),
        }
    }
}

/// Error parsing a trace text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceParseError {
    /// 1-based line number.
    pub line: usize,
    /// What was wrong.
    pub message: String,
}

impl fmt::Display for TraceParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "camera trace line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for TraceParseError {}

/// Ring of trace records with a capacity fixed at creation (no allocation per push).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CameraTrace {
    capacity: usize,
    records: VecDeque<TraceRecord>,
}

impl CameraTrace {
    /// First line of [`to_text`](Self::to_text).
    pub const HEADER: &'static str = "patina-camera-trace v1";
    /// Second line (column names).
    pub const COLUMNS: &'static str = "# tick cx256 cy256 sx sy zoom shot";

    /// An empty ring keeping the newest `capacity` records.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            records: VecDeque::with_capacity(capacity),
        }
    }

    /// Appends a record, dropping the oldest when full.
    pub fn push(&mut self, record: TraceRecord) {
        if self.capacity == 0 {
            return;
        }
        if self.records.len() == self.capacity {
            self.records.pop_front();
        }
        self.records.push_back(record);
    }

    /// Records, oldest first.
    pub fn records(&self) -> impl Iterator<Item = &TraceRecord> + '_ {
        self.records.iter()
    }

    /// Number of records held.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether no record is held.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Ring capacity.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Allocated record slots (never grows while pushing).
    pub(crate) fn allocated(&self) -> usize {
        self.records.capacity()
    }

    /// Drops every record (keeps the capacity).
    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// Text form (LF line endings, trailing newline):
    /// ```text
    /// patina-camera-trace v1
    /// # tick cx256 cy256 sx sy zoom shot
    /// 1 81920 46080 0 0 0 -
    /// ```
    pub fn to_text(&self) -> String {
        records_to_text(self.records.iter())
    }

    /// Parses [`to_text`](Self::to_text) output (CRLF tolerated).
    pub fn parse(text: &str) -> Result<Vec<TraceRecord>, TraceParseError> {
        let mut lines = text.lines().enumerate();
        let err = |line: usize, message: &str| TraceParseError {
            line: line + 1,
            message: message.to_owned(),
        };
        match lines.next() {
            Some((_, l)) if l.trim_end() == Self::HEADER => {}
            Some((i, _)) => return Err(err(i, "missing header")),
            None => return Err(err(0, "empty trace")),
        }
        let mut out = Vec::new();
        for (i, raw) in lines {
            let line = raw.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split(' ').collect();
            if f.len() != 7 {
                return Err(err(i, "expected 7 fields"));
            }
            let int = |s: &str| s.parse::<i64>().map_err(|_| err(i, "bad number"));
            let tick = f[0].parse::<u64>().map_err(|_| err(i, "bad tick"))?;
            let cx = i32::try_from(int(f[1])?).map_err(|_| err(i, "range"))?;
            let cy = i32::try_from(int(f[2])?).map_err(|_| err(i, "range"))?;
            let sx = i32::try_from(int(f[3])?).map_err(|_| err(i, "range"))?;
            let sy = i32::try_from(int(f[4])?).map_err(|_| err(i, "range"))?;
            let zoom = f[5].parse::<u32>().map_err(|_| err(i, "bad zoom"))?;
            let shot = if f[6] == "-" {
                None
            } else {
                Some(f[6].parse::<u32>().map_err(|_| err(i, "bad shot"))?)
            };
            out.push(TraceRecord {
                tick,
                center_256: IVec2::new(cx, cy),
                shake: IVec2::new(sx, sy),
                zoom_steps: zoom,
                shot,
            });
        }
        Ok(out)
    }
}

/// Text form of `records` (the format of [`CameraTrace::to_text`]).
pub fn records_to_text<'a>(records: impl IntoIterator<Item = &'a TraceRecord>) -> String {
    let mut s = String::new();
    s.push_str(CameraTrace::HEADER);
    s.push('\n');
    s.push_str(CameraTrace::COLUMNS);
    s.push('\n');
    for r in records {
        let _ = write!(
            s,
            "{} {} {} {} {} {} ",
            r.tick, r.center_256.x, r.center_256.y, r.shake.x, r.shake.y, r.zoom_steps
        );
        match r.shot {
            Some(id) => {
                let _ = writeln!(s, "{id}");
            }
            None => s.push_str("-\n"),
        }
    }
    s
}
