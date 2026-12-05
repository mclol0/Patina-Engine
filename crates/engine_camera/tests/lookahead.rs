//! Lookahead: step/speed engagement, gap hold, slew limit, stop policies, snap, reduced motion.

mod common;

use common::{Driver, Mover, target, view640};
use engine_camera::{
    CameraMotionPrefs, CameraRigConfig, CameraTarget, Engage, FollowConfig, LookaheadConfig,
    MovingQuantize, QuantizeConfig, StopPolicy,
};
use glam::Vec2;

fn lead_cfg(engage: Engage, gap: u16, stop: StopPolicy) -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig::default(),
        lookahead: LookaheadConfig {
            enabled: true,
            lead_ticks: 12.0,
            max_lead: Vec2::new(48.0, 28.0),
            engage,
            gap_hold_ticks: gap,
            max_slew: 1.0,
            omega: 8.0,
            stop,
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::SubPixel,
        },
        ..CameraRigConfig::default()
    }
}

const STEPS2: Engage = Engage::Steps {
    count: 2,
    window_ticks: 8,
};
const HOLD120: StopPolicy = StopPolicy::Hold {
    release_after_ticks: 120,
};

fn run(d: &mut Driver, ticks: &[CameraTarget]) -> Vec<Vec2> {
    ticks
        .iter()
        .map(|t| {
            d.step(&[*t]);
            d.rig.snapshot().lead
        })
        .collect()
}

#[test]
fn lookahead_ignores_single_step() {
    let mut d = Driver::new(lead_cfg(STEPS2, 30, HOLD120), view640());
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    let mut ticks = m.step_ticks(Vec2::X, 4.0, 8);
    ticks.extend(m.idle(200));
    for lead in run(&mut d, &ticks) {
        assert_eq!(lead, Vec2::ZERO);
    }
}

#[test]
fn lookahead_engages_on_chained_steps() {
    let mut d = Driver::new(lead_cfg(STEPS2, 30, HOLD120), view640());
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    let mut first = m.step_ticks(Vec2::X, 4.0, 8);
    first.extend(m.idle(2));
    for lead in run(&mut d, &first) {
        assert_eq!(lead, Vec2::ZERO, "one step does not engage");
    }
    let mut last = 0.0f32;
    for step in 0..12 {
        let mut ticks = m.step_ticks(Vec2::X, 4.0, 8);
        ticks.extend(m.idle(2));
        for (i, t) in ticks.iter().enumerate() {
            d.step(&[*t]);
            let s = d.rig.snapshot();
            if step == 0 && i == 0 {
                assert!(s.engaged, "engaged at the second step's start");
                assert!(s.lead.x > 0.0);
            }
            assert!(s.lead.x >= last, "monotonic: {} < {last}", s.lead.x);
            assert!(s.lead.x <= 48.0 && s.lead.y == 0.0);
            last = s.lead.x;
        }
    }
    assert!(last > 40.0, "approaches max_lead: {last}");
}

#[test]
fn lookahead_holds_across_rtt_gap() {
    let cfg = lead_cfg(
        Engage::Steps {
            count: 2,
            window_ticks: 31,
        },
        30,
        HOLD120,
    );
    let mut d = Driver::new(cfg, view640());
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    run(&mut d, &m.step_ticks(Vec2::X, 4.0, 8));
    for gap in 1..=30 {
        run(&mut d, &m.step_ticks(Vec2::X, 4.0, 8));
        let mut last = d.rig.snapshot().lead.x;
        for t in m.idle(gap) {
            d.step(&[t]);
            let s = d.rig.snapshot();
            assert!(s.engaged, "gap {gap}: still engaged");
            assert!(s.lead.x >= last, "gap {gap}: lead dropped");
            last = s.lead.x;
        }
    }
    // A 31-tick gap disengages and applies the stop policy (Hold: constant).
    run(&mut d, &m.step_ticks(Vec2::X, 4.0, 8));
    let idle = m.idle(31);
    let leads = run(&mut d, &idle);
    assert!(d.rig.snapshot().lead.x > 0.0);
    assert!(!d.rig.snapshot().engaged);
    assert_eq!(leads[30], leads[29], "held once disengaged");
    for lead in run(&mut d, &m.idle(100)) {
        assert_eq!(lead, leads[30]);
    }
}

#[test]
fn lookahead_slew_limited() {
    let mut d = Driver::new(lead_cfg(STEPS2, 30, HOLD120), view640());
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    let mut prev_lead = Vec2::ZERO;
    let mut prev_screen: Option<Vec2> = None;
    let mut swing_start = None;
    let mut ticks = 0u32;
    // Build up a full +x lead, then reverse.
    for dir in [Vec2::X, Vec2::NEG_X] {
        for _ in 0..30 {
            let mut seq = m.step_ticks(dir, 4.0, 8);
            seq.extend(m.idle(1));
            for t in seq {
                d.step(&[t]);
                ticks += 1;
                let s = d.rig.snapshot();
                let dl = (s.lead - prev_lead).abs();
                assert!(dl.x <= 1.0 + 1.0e-4 && dl.y <= 1.0 + 1.0e-4, "slew {dl:?}");
                // Under Lock the on-screen player position is target − camera (unquantized).
                let screen = t.position.truncate() - s.unquantized_center;
                if let Some(p) = prev_screen {
                    let dv = (screen - p).abs();
                    assert!(dv.x <= 1.0 + 1.0e-3, "on-screen speed change {dv:?}");
                }
                prev_screen = Some(screen);
                if dir == Vec2::NEG_X && swing_start.is_none() && s.lead.x < prev_lead.x {
                    swing_start = Some((ticks - 1, prev_lead.x));
                }
                if dir == Vec2::NEG_X
                    && let Some((start, from)) = swing_start
                {
                    // |Δlead| over n ticks is at most n · max_slew.
                    assert!(from - s.lead.x <= (ticks - start) as f32 + 1.0e-3);
                }
                prev_lead = s.lead;
            }
        }
        if dir == Vec2::X {
            assert!(
                prev_lead.x > 47.9,
                "full lead before the reversal: {prev_lead:?}"
            );
        }
    }
    assert!(prev_lead.x < -47.9, "full reversed lead: {prev_lead:?}");
    let (start, _) = swing_start.expect("swing");
    assert!(ticks - start >= 95, "a 96 px swing is slew-limited");
}

#[test]
fn lookahead_hold_and_release() {
    for stop in [
        StopPolicy::Hold {
            release_after_ticks: 120,
        },
        StopPolicy::Release { delay_ticks: 45 },
    ] {
        let wait = match stop {
            StopPolicy::Hold {
                release_after_ticks,
            } => release_after_ticks,
            StopPolicy::Release { delay_ticks } => delay_ticks,
        };
        let mut d = Driver::new(lead_cfg(STEPS2, 4, stop), view640());
        let mut m = Mover { pos: Vec2::ZERO };
        d.cut(m.pos);
        for _ in 0..20 {
            let mut seq = m.step_ticks(Vec2::X, 4.0, 8);
            seq.extend(m.idle(1));
            run(&mut d, &seq);
        }
        let full = d.rig.snapshot().lead;
        assert!(full.x > 40.0);
        // One idle tick already ran; the gap hold covers 4 idle ticks, so the stop is detected
        // on the 5th idle tick (index 3 here) and the lead is frozen for `wait` ticks.
        let leads = run(&mut d, &m.idle(5 + u32::from(wait) + 200));
        let stop_at = 3;
        let stopped = leads[stop_at - 1];
        assert!(!d.rig.snapshot().engaged);
        for (i, l) in leads[stop_at..stop_at + usize::from(wait)]
            .iter()
            .enumerate()
        {
            assert_eq!(*l, stopped, "{stop:?}: held exactly at {i}");
        }
        let mut prev = stopped;
        for l in &leads[stop_at + usize::from(wait)..] {
            assert!(
                (l.x - prev.x).abs() <= 1.0 + 1.0e-4,
                "released at the slew limit"
            );
            assert!(l.x <= prev.x);
            prev = *l;
        }
        assert_eq!(prev, Vec2::ZERO, "{stop:?}: back to zero");
    }
    // A direction change releases a held lead at once.
    let mut d = Driver::new(lead_cfg(STEPS2, 4, HOLD120), view640());
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    for _ in 0..20 {
        let mut seq = m.step_ticks(Vec2::X, 4.0, 8);
        seq.extend(m.idle(1));
        run(&mut d, &seq);
    }
    let held = run(&mut d, &m.idle(10));
    let before = *held.last().unwrap();
    let back = run(&mut d, &m.step_ticks(Vec2::NEG_X, 4.0, 8));
    assert!(back[0].x < before.x, "released on the reversal tick");
    assert_eq!(d.rig.snapshot().lead_target, Vec2::ZERO);
}

#[test]
fn lookahead_snaps_to_zero() {
    for rq in [1.0f32, 0.5, 0.25] {
        let cfg = CameraRigConfig {
            quantize: QuantizeConfig {
                rest_quantum_px: Some(rq),
                moving: MovingQuantize::SubPixel,
            },
            ..lead_cfg(STEPS2, 4, StopPolicy::Release { delay_ticks: 0 })
        };
        let mut d = Driver::new(cfg, view640());
        let mut m = Mover { pos: Vec2::ZERO };
        d.cut(m.pos);
        for _ in 0..8 {
            let mut seq = m.step_ticks(Vec2::Y, 4.0, 8);
            seq.extend(m.idle(1));
            run(&mut d, &seq);
        }
        let mut reached = false;
        for t in m.idle(400) {
            d.step(&[t]);
            let s = d.rig.snapshot();
            if s.lead_target == Vec2::ZERO {
                assert!(
                    s.lead.y == 0.0 || s.lead.y.abs() >= rq * 0.5,
                    "rq {rq}: lead {:?} not snapped",
                    s.lead
                );
            }
            if s.lead == Vec2::ZERO {
                reached = true;
            } else {
                assert!(!reached, "rq {rq}: stays exactly 0");
            }
        }
        assert!(reached);
    }
}

#[test]
fn lookahead_off_under_reduced_motion() {
    let mut d = Driver::new(lead_cfg(STEPS2, 30, HOLD120), view640());
    d.prefs = CameraMotionPrefs::REDUCED;
    let mut m = Mover { pos: Vec2::ZERO };
    d.cut(m.pos);
    for _ in 0..10 {
        let mut seq = m.step_ticks(Vec2::X, 4.0, 8);
        seq.extend(m.idle(1));
        for t in seq {
            let pose = d.step(&[t]);
            assert_eq!(pose.lead, Vec2::ZERO);
            // A pure lock.
            assert_eq!(d.rig.snapshot().unquantized_center, t.position.truncate());
        }
    }
    // Lead on, then the preference switches off mid-lead.
    d.prefs = CameraMotionPrefs::FULL;
    for _ in 0..10 {
        let mut seq = m.step_ticks(Vec2::X, 4.0, 8);
        seq.extend(m.idle(1));
        run(&mut d, &seq);
    }
    assert!(d.rig.snapshot().lead.x > 0.0);
    d.prefs = CameraMotionPrefs {
        lookahead: false,
        ..CameraMotionPrefs::FULL
    };
    let pose = d.step(&[target(m.pos, None, false)]);
    assert_eq!(pose.lead, Vec2::ZERO);
    assert_eq!(d.rig.snapshot().unquantized_center, m.pos);
}

#[test]
fn lookahead_engages_on_speed() {
    let cfg = lead_cfg(
        Engage::Speed {
            min: 1.5,
            ticks: 10,
        },
        30,
        HOLD120,
    );
    let mut d = Driver::new(cfg, view640());
    let mut p = Vec2::ZERO;
    d.cut(p);
    for tick in 1..=30u32 {
        p.x += 2.0;
        d.step(&[target(p, None, false)]);
        assert_eq!(d.rig.snapshot().engaged, tick >= 10, "tick {tick}");
    }
    // Slower than `min` while still moving: disengaged at once.
    p.x += 1.0;
    d.step(&[target(p, None, false)]);
    assert!(!d.rig.snapshot().engaged);
    // Re-engage, then stop: the gap hold keeps the speed for 30 ticks.
    for _ in 0..12 {
        p.x += 2.0;
        d.step(&[target(p, None, false)]);
    }
    assert!(d.rig.snapshot().engaged);
    for i in 1..=31u32 {
        d.step(&[target(p, None, false)]);
        assert_eq!(d.rig.snapshot().engaged, i <= 30, "idle tick {i}");
    }
}

/// `Hold` releases linearly at the slew limit (after its delay and on a reversal); `Release`
/// eases back on the lead spring (it starts slower than the slew limit).
#[test]
fn lookahead_hold_releases_linearly_release_eases() {
    let full_lead = |stop: StopPolicy| {
        let mut d = Driver::new(lead_cfg(STEPS2, 4, stop), view640());
        let mut m = Mover { pos: Vec2::ZERO };
        d.cut(m.pos);
        for _ in 0..20 {
            let mut seq = m.step_ticks(Vec2::X, 4.0, 8);
            seq.extend(m.idle(1));
            run(&mut d, &seq);
        }
        assert!(d.rig.snapshot().lead.x > 40.0);
        (d, m)
    };
    let wait = 10u16;
    let mut released = Vec::new();
    for stop in [
        StopPolicy::Hold {
            release_after_ticks: wait,
        },
        StopPolicy::Release { delay_ticks: wait },
    ] {
        let (mut d, m) = full_lead(stop);
        let leads = run(&mut d, &m.idle(5 + u32::from(wait) + 200));
        // The stop is detected on idle index 3 (see `lookahead_hold_and_release`).
        let stopped = leads[2].x;
        let after = &leads[3 + usize::from(wait)..];
        let mut prev = stopped;
        let mut deltas = Vec::new();
        for l in after {
            deltas.push(prev - l.x);
            prev = l.x;
        }
        assert_eq!(prev, 0.0, "{stop:?}: back to zero");
        match stop {
            StopPolicy::Hold { .. } => {
                // Exactly max_slew per tick until the last remainder.
                let moving: Vec<f32> = deltas.iter().copied().filter(|d| *d != 0.0).collect();
                let (last, body) = moving.split_last().expect("released");
                assert!(body.iter().all(|d| *d == 1.0), "{stop:?}: {body:?}");
                assert!(*last > 0.0 && *last <= 1.0);
                assert_eq!(
                    after[0].x,
                    stopped - 1.0,
                    "released at the slew limit at once"
                );
            }
            StopPolicy::Release { .. } => {
                assert!(
                    deltas[0] > 0.0 && deltas[0] < 1.0,
                    "{stop:?}: eases in ({})",
                    deltas[0]
                );
                assert!(deltas.iter().all(|d| *d >= 0.0 && *d <= 1.0 + 1.0e-4));
            }
        }
        released.push(leads);
    }
    assert_ne!(released[0], released[1], "Hold and Release differ");

    // A reversal under Hold also releases linearly; under Release it eases.
    for (stop, linear) in [
        (HOLD120, true),
        (StopPolicy::Release { delay_ticks: 120 }, false),
    ] {
        let (mut d, mut m) = full_lead(stop);
        let held = run(&mut d, &m.idle(10));
        let before = held.last().expect("held").x;
        let back = run(&mut d, &m.step_ticks(Vec2::NEG_X, 4.0, 8));
        let first = before - back[0].x;
        if linear {
            assert_eq!(first, 1.0, "{stop:?}");
            for w in back.windows(2) {
                assert_eq!(w[0].x - w[1].x, 1.0, "{stop:?}: linear while unengaged");
            }
        } else {
            assert!(first > 0.0 && first < 1.0, "{stop:?}: eases ({first})");
        }
    }
}

/// With a slew limit below half the rest quantum, the snap to zero never moves the lead by more
/// than the slew limit: the linear release (`Hold`) changes by at most `max_slew` per tick and
/// ends exactly at zero; the spring release (`Release`) changes by at most its slewed step plus
/// a snap of at most `max_slew`.
#[test]
fn lookahead_snap_respects_a_small_slew_limit() {
    let slew = 0.25f32;
    for (stop, bound) in [
        (
            StopPolicy::Hold {
                release_after_ticks: 5,
            },
            slew,
        ),
        (StopPolicy::Release { delay_ticks: 5 }, 2.0 * slew),
    ] {
        let cfg = CameraRigConfig {
            lookahead: LookaheadConfig {
                max_lead: Vec2::new(3.0, 3.0),
                max_slew: slew,
                ..lead_cfg(STEPS2, 4, stop).lookahead
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(2.0),
                moving: MovingQuantize::SubPixel,
            },
            ..lead_cfg(STEPS2, 4, stop)
        };
        let mut d = Driver::new(cfg, view640());
        let mut m = Mover { pos: Vec2::ZERO };
        d.cut(m.pos);
        let mut ticks = Vec::new();
        for _ in 0..12 {
            ticks.extend(m.step_ticks(Vec2::X, 4.0, 8));
            ticks.extend(m.idle(1));
        }
        ticks.extend(m.idle(200));
        let leads = run(&mut d, &ticks);
        assert!(
            leads.iter().any(|l| l.x >= 2.5),
            "{stop:?}: the lead builds up"
        );
        let mut prev = Vec2::ZERO;
        for (i, l) in leads.iter().enumerate() {
            let dl = (*l - prev).abs().max_element();
            assert!(dl <= bound + 1.0e-5, "{stop:?} tick {i}: {prev:?} -> {l:?}");
            prev = *l;
        }
        assert_eq!(prev, Vec2::ZERO, "{stop:?}: back to exactly zero");
    }
}
