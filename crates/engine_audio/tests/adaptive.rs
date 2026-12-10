#![cfg(feature = "adaptive")]
use engine_audio::adaptive::{
    AdaptiveScore, MusicClock, ReverbZone, StemSet, VoiceAcoustics, WeatherAmbience,
};
use engine_audio::{Bus, Mixer, MixerCommand, SfxParams, Sound, VoiceId};
use std::{collections::BTreeMap, sync::Arc};
fn score() -> Arc<AdaptiveScore> {
    let d = StemSet {
        milli_bpm: 120_000,
        beats_per_bar: 2,
        loop_bars: 1,
        stems: vec!["bass".into(), "bell".into()],
        states: BTreeMap::from([
            ("calm".into(), vec![1., 0.]),
            ("danger".into(), vec![0.5, 1.]),
        ]),
    };
    Arc::new(
        AdaptiveScore::bind(d, |key| {
            let (n, rate, value) = if key == "bass" {
                (1000, 1000, 0.25)
            } else {
                (803, 803, 0.5)
            };
            Some(Arc::new(Sound::from_samples(vec![value; n], 1, rate)))
        })
        .unwrap(),
    )
}
#[test]
fn stems_enter_at_the_downbeat_regardless_of_render_block_size() {
    fn play(chunk: usize) -> Vec<f32> {
        let mut m = Mixer::new(1000, 1, 4);
        m.apply(MixerCommand::StartScore(score(), "calm".into()));
        let mut data = vec![0.; 2507];
        m.render(&mut data[..143]);
        m.apply(MixerCommand::ScoreState {
            state: "danger".into(),
            fade_ms: 0,
        });
        for block in data[143..].chunks_mut(chunk) {
            m.render(block)
        }
        let c = m.music_clock().unwrap();
        assert_eq!((c.bar(), c.beat(), c.frame()), (2, 5, 2507));
        data
    }
    let expected = play(1);
    assert_eq!(play(257), expected);
    assert!(expected[..1000].iter().all(|&v| v == 0.25));
    assert!(expected[1000..].iter().all(|&v| v == 0.625));
    let c = MusicClock::new(44100, 123_456, 7).unwrap();
    assert_eq!(
        c.bar_frame(12345),
        (12345_u64 * 44100 * 60000 * 7).div_ceil(123456)
    );
}
fn acoustic(id: u64, priority: i16, occlusion: f32, samples: Vec<f32>) -> MixerCommand {
    MixerCommand::PlayAcousticSfx {
        id: VoiceId(id),
        key: id,
        sound: Arc::new(Sound::from_samples(samples, 1, 48000)),
        channels: [1.; 2],
        profile: VoiceAcoustics {
            priority,
            occlusion,
        },
        params: SfxParams::default(),
    }
}
#[test]
fn walls_attenuate_high_frequencies_and_low_priority_sounds_yield() {
    let wave: Vec<_> = (0..2048)
        .map(|i| if i % 2 == 0 { 0.8 } else { -0.8 })
        .collect();
    let profile = VoiceAcoustics::between([9., 0., 0.], [0.; 3], 4, |a, b| a[0] < 3. && b[0] > 3.);
    let mut m = Mixer::new(48000, 1, 1);
    m.apply(acoustic(1, 4, profile.occlusion, wave));
    m.apply(acoustic(2, 0, 0., vec![0.99; 2048]));
    let mut block = [0.; 1024];
    m.render(&mut block);
    assert!(block[128..].iter().all(|v| v.abs() < 0.025));
    m.apply(MixerCommand::UpdateAcoustics(
        VoiceId(1),
        [1.; 2],
        VoiceAcoustics {
            priority: 4,
            occlusion: 0.,
        },
    ));
    m.render(&mut block);
    assert!(block.iter().all(|v| v.abs() > 0.79));
}
#[test]
fn cave_has_delayed_energy_and_a_calm_muted_world_is_silent() {
    let room = ReverbZone {
        min: [0., 0.],
        max: [80., 60.],
        edge_px: 10.,
        wet: 1.,
    };
    assert_eq!(room.at([5., 30.]), 0.5);
    assert_eq!(room.at([-1., 0.]), 0.);
    let mut m = Mixer::new(48000, 1, 2);
    m.apply(MixerCommand::SetRoom(room.at([30., 30.])));
    m.render(&mut vec![0.; 1500]);
    m.apply(acoustic(10, 0, 0., vec![0.5, 0.]));
    let mut data = vec![0.; 3800];
    m.render(&mut data);
    assert_eq!(data[0], 0.5);
    assert!(data[3504] > 0.2);
    m.apply(MixerCommand::StopAll);
    m.apply(MixerCommand::SetWeather(WeatherAmbience {
        wind: 1.,
        rain: 0.8,
    }));
    m.render(&mut data);
    assert!(data.iter().any(|v| v.abs() > 0.02));
    m.apply(MixerCommand::SetBusGain(Bus::Master, 0.));
    m.render(&mut data);
    m.render(&mut data);
    assert!(data.iter().all(|&v| v == 0.0));
}
#[test]
fn device_reports_mixed_position_and_honors_score_stop_duration() {
    let watch = Arc::new(std::sync::Mutex::new(None));
    let mut m = Mixer::new(1000, 1, 2);
    m.apply(MixerCommand::ObserveScoreClock(Arc::clone(&watch)));
    m.apply(MixerCommand::StartScore(score(), "calm".into()));
    m.render(&mut [0.; 509]);
    assert_eq!(watch.lock().unwrap().unwrap().frame(), 509);
    m.apply(MixerCommand::StopMusic { fade_secs: 0.010 });
    let mut r = [0.; 12];
    m.render(&mut r);
    assert!(r[0] > r[7] && r[7] > 0.);
    assert_eq!(r[10], 0.0);
    assert!(watch.lock().unwrap().is_none());
}
#[test]
fn victory_stinger_enters_on_the_bar_and_ducks_the_score() {
    let mut m = Mixer::new(1000, 1, 3);
    m.apply(MixerCommand::StartScore(score(), "calm".into()));
    m.render(&mut [0.; 1]);
    m.apply(MixerCommand::BarStinger(
        Arc::new(Sound::from_samples(vec![0.5; 100], 1, 1000)),
        engine_audio::StingerParams {
            volume: 1.,
            duck_to: 0.5,
            bus: Bus::Sfx,
        },
    ));
    let mut d = vec![0.; 1110];
    m.render(&mut d);
    assert_eq!(d[998], 0.25);
    assert!(d[999] > 0.7);
    assert_eq!(d[1098], 0.625);
    assert!(d[1099] < 0.13);
    assert!(d[1109] > d[1099]);
}
