use super::*;

fn ticks(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

fn span(key: u8, from: f32, to: f32, length: u32, ease: Ease) -> Clip<u8, f32> {
    Clip::Span {
        target: key,
        from,
        to,
        ticks: ticks(length),
        ease,
    }
}

fn check(ease: Ease, quarter: u32, half: u32) {
    let timeline = span(0, 0., 1., 4, ease.clone()).compile().unwrap();
    for (tick, bits) in [(0, 0), (1, quarter), (2, half), (4, 1f32.to_bits())] {
        let mut actual = None;
        timeline.sample(tick, |_, value| actual = Some(value.to_bits()));
        assert_eq!(actual, Some(bits), "{ease:?} at tick {tick}");
    }
}

#[test]
fn exact_ticks_for_all_easings() {
    use Family::*;
    check(Ease::Linear, 0.25f32.to_bits(), 0.5f32.to_bits());
    check(Ease::SmoothStep, 0.15625f32.to_bits(), 0.5f32.to_bits());
    // Independent binary32 goldens at 1/4 and 1/2, including libm curves on WASI.
    for (family, [in_q, in_h, out_q, out_h, io_q]) in [
        (
            Quadratic,
            [0x3d800000, 0x3e800000, 0x3ee00000, 0x3f400000, 0x3e000000],
        ),
        (
            Cubic,
            [0x3c800000, 0x3e000000, 0x3f140000, 0x3f600000, 0x3d800000],
        ),
        (
            Quartic,
            [0x3b800000, 0x3d800000, 0x3f2f0000, 0x3f700000, 0x3d000000],
        ),
        (
            Quintic,
            [0x3a800000, 0x3d000000, 0x3f434000, 0x3f780000, 0x3c800000],
        ),
        (
            Sine,
            [0x3d9be50c, 0x3e95f61a, 0x3ec3ef15, 0x3f3504f3, 0x3e15f61a],
        ),
        (
            Circular,
            [0x3d0210a7, 0x3e0930a3, 0x3f2953fd, 0x3f5db3d7, 0x3d8930a3],
        ),
        (
            Exponential,
            [0x3b952a3e, 0x3cf83e10, 0x3f52f380, 0x3f783e10, 0x3c783e10],
        ),
        (
            Bounce,
            [0x3ce00000, 0x3e700000, 0x3ef20000, 0x3f440000, 0x3df00000],
        ),
        (
            Back,
            [0xbd835a08, 0xbdb39abf, 0x3f5141c3, 0x3f8b39ac, 0xbd339abf],
        ),
        (
            Elastic,
            [0xbbb504f3, 0xbc800000, 0x3f695f62, 0x3f820000, 0xbc000000],
        ),
    ] {
        check(Ease::In(family), in_q, in_h);
        check(Ease::Out(family), out_q, out_h);
        check(Ease::InOut(family), io_q, 0.5f32.to_bits());
    }
    let curve: Ease = serde_json::from_str(
        r#"{"curve":[{"at":0,"value":0},{"at":43690,"value":21845},{"at":65535,"value":65535}]}"#,
    )
    .unwrap();
    check(curve, 0.125f32.to_bits(), 0.25f32.to_bits());
}

#[test]
fn delay_groups_loops_cancellation_and_completion() {
    let movement = span(1, 0., 4., 2, Ease::Linear);
    let clip = Clip::Parallel(vec![
        Clip::Sequence(vec![
            Clip::Delay(ticks(1)),
            Clip::Repeat {
                cycles: ticks(2),
                ping_pong: true,
                clip: Box::new(movement.clone()),
            },
        ]),
        Clip::Repeat {
            cycles: ticks(2),
            ping_pong: false,
            clip: Box::new(span(2, 1., 5., 2, Ease::Linear)),
        },
    ]);
    let timeline = clip.compile().unwrap();
    assert_eq!(timeline.duration_ticks(), 9);
    let mut plays = Tweens::default();
    let play = plays.play(timeline, Some("arrived".into())).unwrap();
    let cancelled = plays
        .play(movement.compile().unwrap(), Some("unused".into()))
        .unwrap();
    assert!(plays.cancel(cancelled));
    assert!(!plays.cancel(cancelled));
    let mut cues = Vec::new();
    for (tick, (a, b)) in [
        (None, 1.),
        (Some(0.), 3.),
        (Some(2.), 5.),
        (Some(4.), 3.),
        (Some(2.), 5.),
        (Some(0.), 5.),
        (Some(2.), 5.),
        (Some(4.), 5.),
        (Some(2.), 5.),
        (Some(0.), 5.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut sample = BTreeMap::new();
        plays.step(
            |id, key, v| {
                assert_eq!(id, play);
                sample.insert(*key, v);
            },
            |id, cue| cues.push((tick, id, cue.unwrap().to_owned())),
        );
        assert_eq!(sample.get(&1).copied(), a);
        assert_eq!(sample[&2], b);
    }
    assert!(plays.is_empty());
    plays.step(|_, _, _| panic!(), |_, _| panic!());
    assert_eq!(cues, [(9, play, "arrived".to_owned())]);
}

#[test]
fn rejected_assets_never_enter_playback() {
    type TestClip = Clip<u8, f32>;
    let movement = span(1, 0., 4., 2, Ease::Linear);
    assert!(
        Clip::Parallel(vec![movement.clone(), movement])
            .compile()
            .is_err()
    );
    assert!(TestClip::Sequence(vec![]).compile().is_err());
    let mut long = TestClip::Delay(ticks(u32::MAX));
    for _ in 0..2 {
        long = Clip::Repeat {
            cycles: ticks(u32::MAX),
            ping_pong: false,
            clip: Box::new(long),
        };
    }
    assert!(long.compile().is_err());
    let mut deep = TestClip::Delay(ticks(1));
    for _ in 0..33 {
        deep = Clip::Sequence(vec![deep]);
    }
    assert!(deep.compile().is_err());
    assert!(serde_json::from_str::<TestClip>(r#"{"delay":0}"#).is_err());
    assert!(span(1, f32::NAN, 0., 1, Ease::Linear).compile().is_err());
    for keys in [
        vec![],
        vec![
            Key { at: 0, value: 0 },
            Key {
                at: 65535,
                value: 65535,
            },
            Key {
                at: 65535,
                value: 65535,
            },
        ],
    ] {
        assert!(span(1, 0., 1., 2, Ease::Curve(keys)).compile().is_err());
    }
}

#[test]
fn custom_types_vectors_and_colours() {
    #[derive(Clone, PartialEq, Debug)]
    struct Pixels(i32);
    impl Interpolate for Pixels {
        fn compatible(&self, _: &Self) -> bool {
            true
        }
        fn mix(&self, to: &Self, t: f64) -> Self {
            Self((f64::from(self.0) * (1. - t) + f64::from(to.0) * t).round() as i32)
        }
    }
    let clip = Clip::Span {
        target: "width",
        from: Pixels(0),
        to: Pixels(7),
        ticks: ticks(2),
        ease: Ease::Linear,
    };
    clip.compile()
        .unwrap()
        .sample(1, |_, value| assert_eq!(value, Pixels(4)));
    assert_eq!(
        Vec2::new(-4., 4.).mix(&Vec2::new(4., 0.), 0.5),
        Vec2::new(0., 2.)
    );
    assert_eq!(
        Color::TRANSPARENT.mix(&Color::WHITE, 0.5).to_array(),
        [0.5; 4]
    );
    assert_eq!(f32::MIN.mix(&f32::MAX, 0.5), 0.);
    assert_eq!((-0f32).mix(&1., 0.).to_bits(), (-0f32).to_bits());
}
