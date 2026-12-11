//! Opt-in CPU timings for registered systems. A report is diagnostic data and never enters a
//! save, deterministic digest or simulation decision. Add a FrameProfiler to the app's resources.
pub mod budget;
use crate::{Resources, Stage, Time};
use serde::Serialize;
use std::{collections::VecDeque, time::Duration};

/// Maximum distinct system slots retained in a frame. Further calls are counted as omitted.
pub const MAX_SCOPES: usize = 128;
/// Maximum number of completed per-frame reports kept in an app.
pub const MAX_FRAMES: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct SystemScope {
    pub stage: Stage,
    pub slot: u32,
    pub name: &'static str,
    pub calls: u32,
    pub total_ns: u64,
    pub peak_ns: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrameReport {
    pub frame: u64,
    /// Elapsed CPU-side time spent in the complete tick pipeline.
    pub elapsed_ns: u64,
    pub fixed_steps: u32,
    pub omitted_calls: u32,
    pub systems: Vec<SystemScope>,
}

#[derive(Default)]
pub struct FrameProfiler {
    current: Option<(web_time::Instant, FrameReport)>,
    history: VecDeque<FrameReport>,
}

impl FrameProfiler {
    pub fn reports(&self) -> &VecDeque<FrameReport> {
        &self.history
    }

    pub(crate) fn record(
        &mut self,
        stage: Stage,
        slot: usize,
        name: &'static str,
        elapsed: Duration,
    ) {
        let Some((_, frame)) = self.current.as_mut() else {
            return;
        };
        let total_ns = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        if let Ok(slot) = u32::try_from(slot) {
            if let Some(scope) = frame
                .systems
                .iter_mut()
                .rev()
                .find(|s| s.stage == stage && s.slot == slot)
            {
                scope.calls = scope.calls.saturating_add(1);
                scope.total_ns = scope.total_ns.saturating_add(total_ns);
                scope.peak_ns = scope.peak_ns.max(total_ns);
                return;
            }
            if frame.systems.len() < MAX_SCOPES {
                frame.systems.push(SystemScope {
                    stage,
                    slot,
                    name,
                    calls: 1,
                    total_ns,
                    peak_ns: total_ns,
                });
                return;
            }
        }
        frame.omitted_calls = frame.omitted_calls.saturating_add(1);
    }

    pub(crate) fn finish_frame(&mut self, steps: u32) {
        if let Some((start, mut frame)) = self.current.take() {
            frame.elapsed_ns = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
            frame.fixed_steps = steps;
            if self.history.len() == MAX_FRAMES {
                self.history.pop_front();
            }
            self.history.push_back(frame);
        }
    }
}

pub(crate) fn begin_frame(resources: &mut Resources) {
    let frame = resources
        .get::<Time>()
        .map_or(0, |t| t.frame_count().saturating_add(1));
    if let Some(profile) = resources.get_mut::<FrameProfiler>() {
        profile.current = Some((
            web_time::Instant::now(),
            FrameReport {
                frame,
                elapsed_ns: 0,
                fixed_steps: 0,
                omitted_calls: 0,
                systems: Vec::new(),
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, AppConfig};

    #[test]
    fn scopes_count_fixed_substeps_extract_and_render_and_bound_history() {
        let mut app = App::new(AppConfig {
            fixed_hz: 100.,
            worker_threads: Some(1),
            ..Default::default()
        });
        app.insert_resource(FrameProfiler::default());
        app.add_named_system(Stage::FixedUpdate, "walk", |_, _| {});
        app.add_extract_system(|_, _, _| {});
        app.add_render_system(|_, _, _| {});
        for _ in 0..=MAX_FRAMES {
            app.tick_frame_with_dt(Duration::from_millis(30));
        }
        let reports = app.resources.get::<FrameProfiler>().unwrap().reports();
        assert_eq!(reports.len(), MAX_FRAMES);
        assert_eq!(reports[0].frame, 2);
        let last = reports.back().unwrap();
        assert_eq!(last.fixed_steps, 3);
        assert_eq!(last.systems[0].name, "walk");
        assert_eq!(last.systems[0].calls, 3);
        assert_eq!(last.systems[1].stage, Stage::Extract);
        assert_eq!(last.systems[2].stage, Stage::Render);
        assert!(
            last.systems
                .iter()
                .all(|s| s.total_ns >= s.peak_ns && s.total_ns <= last.elapsed_ns)
        );
    }

    #[test]
    fn repeated_labels_have_distinct_slots_and_overflow_is_visible() {
        let mut app = App::new(AppConfig {
            worker_threads: Some(1),
            ..Default::default()
        });
        app.insert_resource(FrameProfiler::default());
        for _ in 0..MAX_SCOPES + 2 {
            app.add_named_system(Stage::Update, "duplicate", |_, _| {});
        }
        app.tick_frame_with_dt(Duration::ZERO);
        let report = app
            .resources
            .get::<FrameProfiler>()
            .unwrap()
            .reports()
            .back()
            .unwrap();
        assert_eq!(report.systems.len(), MAX_SCOPES);
        assert_eq!(report.omitted_calls, 2);
        assert_eq!(report.systems[1].slot, 1);
    }
}
