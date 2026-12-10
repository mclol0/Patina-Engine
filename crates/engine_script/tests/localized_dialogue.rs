use engine_script::{
    BehaviorRegistry, DialogueCue, InteractionIntent, ScriptRuntime, compile_pscript,
};
use std::collections::BTreeMap;

#[test]
fn guide_delivers_key_to_the_interacting_player_and_legacy_cues_still_load() {
    let path = "guide.pscript";
    let src = include_str!("../../engine/examples/ui_audio_locales/content/guide.pscript");
    let compiled = compile_pscript(path, src, &BehaviorRegistry::with_patina_defaults());
    let mut vm = ScriptRuntime::new();
    vm.register_behavior(compiled.artifact.expect("valid localized script"));
    vm.spawn_instance(7, path, BTreeMap::new()).unwrap();
    vm.register_session("guest", 12);
    let tick = vm.step_tick(
        1,
        &[InteractionIntent {
            session: "guest".into(),
            sequence: 1,
            target: 7,
        }],
        None,
    );
    assert!(tick.diagnostics.is_empty());
    assert_eq!(tick.dialogue.len(), 1);
    let cue = &tick.dialogue[0];
    assert_eq!(cue.to, 12);
    assert_eq!(cue.key.as_ref().unwrap().0, "guide-welcome");
    let old: DialogueCue =
        serde_json::from_str(r#"{"delivery_id":1,"from":7,"to":12,"tick":1,"text":"Hello"}"#)
            .unwrap();
    assert!(old.key.is_none());
}
