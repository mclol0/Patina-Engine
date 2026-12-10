use engine_core::digest::canonical_digest;
use engine_timeline::{Cue, Player, Timeline};
use serde_json::{Value, json};
const INTRO: &str = include_str!("../../../testdata/timeline/gate-intro.json");
fn definition() -> Timeline {
    serde_json::from_str(INTRO).unwrap()
}
#[test]
fn seeking_forward_or_backward_equals_playback_with_real_rig_shots_and_tweens() {
    let data = definition();
    let mut play = Player::new(&data).unwrap();
    play.play();
    let mut seek = Player::new(&data).unwrap();
    let mut expected = std::collections::BTreeMap::new();
    let mut cues = Vec::new();
    for at in [
        0, 1, 89, 90, 120, 360, 421, 479, 480, 605, 625, 980, 1030, 1200, 1560, 1580, 1700, 1799,
        1800,
    ] {
        cues.extend(play.advance(at - play.tick()));
        let f = play.snapshot();
        seek.seek(at).unwrap();
        assert_eq!(seek.snapshot(), f);
        expected.insert(at, f);
    }
    for (&at, f) in expected.iter().rev() {
        seek.seek(at).unwrap();
        assert_eq!(&seek.snapshot(), f);
    }
    assert_eq!(cues.len(), 7);
    assert_eq!(expected[&480].transforms["ranger"].to_array(), [124., 108.]);
    assert_eq!(
        expected[&625].subtitle.as_ref().unwrap().key.0,
        "gate-intro-warning"
    );
    assert!(expected[&625].weather.precipitation_rate > 0.6);
    assert_ne!(expected[&89].camera.center, expected[&625].camera.center);
    let digest = canonical_digest(json!({"frames":expected,"cues":cues})).unwrap();
    assert_eq!(
        digest,
        "444e616af435304a5259851a53cebda6a1e013d683209e30661b46514bc646d3"
    );
}
#[test]
fn skip_delivers_only_uncrossed_required_script_signals_and_matches_authored_end() {
    let data = definition();
    let mut p = Player::new(&data).unwrap();
    p.play();
    p.advance(1600);
    p.pause();
    assert!(p.advance(10).is_empty());
    assert_eq!(p.tick(), 1600);
    assert!(matches!(p.skip().as_slice(),[Cue::Script{trigger,..}] if trigger=="intro.complete"));
    assert_eq!(p.required_cues_at_cursor().len(), 2);
    assert!(p.skip().is_empty());
    let end = p.snapshot();
    p.restart();
    assert_eq!(p.tick(), 0);
    assert!(p.playing());
    assert_eq!(p.skip().len(), 2);
    assert_eq!(p.snapshot(), end);
    p.seek(625).unwrap();
    assert!(p.required_cues_at_cursor().is_empty());
    assert!(p.seek(1801).is_err());
    assert_eq!(p.tick(), 625);
}
#[test]
fn first_and_last_edges_and_same_tick_author_order_are_preserved() {
    let data:Timeline=serde_json::from_value(json!({"duration":1,"tracks":[
        {"type":"script","clips":[{"at":0,"actor":"a","trigger":"start","required":true},{"at":1,"actor":"a","trigger":"end","required":true}]},
        {"type":"audio","clips":[{"at":0,"value":"bell"}]}]})).unwrap();
    let mut p = Player::new(&data).unwrap();
    p.play();
    assert!(p.advance(0).is_empty());
    assert!(matches!(
        p.advance(20).as_slice(),
        [
            Cue::Script { at: 0, .. },
            Cue::Audio { at: 0, .. },
            Cue::Script { at: 1, .. }
        ]
    ));
    assert!(p.advance(1).is_empty());
    p.restart();
    p.pause();
    assert_eq!(p.skip().len(), 2);
}
#[test]
fn invalid_overlap_unknown_track_and_out_of_bounds_clip_are_rejected() {
    for (path, v) in [
        ("/tracks/0/clips/1/at", json!(10)),
        ("/tracks/4/clips/0/ticks", json!(99999)),
        ("/tracks/1/actor", json!("ranger")),
        ("/duration", json!(0)),
        ("/tracks/7/type", json!("unhandled")),
    ] {
        let mut data: Value = serde_json::from_str(INTRO).unwrap();
        *data.pointer_mut(path).unwrap() = v;
        assert!(
            serde_json::from_value::<Timeline>(data)
                .map_err(|e| e.to_string())
                .and_then(|t| t.validate())
                .is_err()
        );
    }
}
