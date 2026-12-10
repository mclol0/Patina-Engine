use engine::script::{
    BehaviorRegistry, RuntimeCheckpoint, ScriptRuntime, ScriptValue, compile_pscript,
};
use engine::timeline::Cue;
use std::collections::BTreeMap;

const MANIFEST: &str = include_str!("../../../../testdata/timeline/patina.project.json");
const BEHAVIOR: &str = include_str!("../../../../testdata/timeline/scene.pscript");
const ASSET: &str = "scene.pscript";
const GATE: u64 = 1;
const WARDEN: u64 = 2;
const RANGER: u64 = 3;

pub(super) struct SceneScripts {
    runtime: ScriptRuntime,
    start: RuntimeCheckpoint,
    actors: BTreeMap<String, u64>,
}
impl SceneScripts {
    pub fn new() -> Self {
        let (registry, _) =
            BehaviorRegistry::from_project_manifest_json(MANIFEST).expect("bundled vocabulary");
        let output = compile_pscript(ASSET, BEHAVIOR, &registry);
        let mut runtime = ScriptRuntime::new();
        runtime.register_behavior(
            output
                .artifact
                .unwrap_or_else(|| panic!("{:?}", output.diagnostics)),
        );
        for id in [GATE, WARDEN, RANGER] {
            runtime.spawn_instance(id, ASSET, BTreeMap::new()).unwrap();
        }
        let start = runtime.checkpoint();
        Self {
            runtime,
            start,
            actors: BTreeMap::from([
                ("gate".into(), GATE),
                ("warden".into(), WARDEN),
                ("ranger".into(), RANGER),
            ]),
        }
    }
    pub fn restore(&mut self) {
        self.runtime.restore(self.start.clone()).unwrap();
    }
    pub fn dispatch(&mut self, cue: &Cue) {
        let Cue::Script { at, .. } = cue else {
            return;
        };
        engine::cinematics::dispatch_script(
            std::slice::from_ref(cue),
            &mut self.runtime,
            u64::from(*at),
            &self.actors,
        )
        .unwrap();
        let outcome = self.runtime.step_tick(u64::from(*at), &[], None);
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }
    pub fn unlocked(&self) -> bool {
        self.runtime.instance_state(GATE, "unlocked") == Some(&ScriptValue::Bool(true))
    }
    pub fn finished(&self) -> bool {
        self.runtime.instance_state(RANGER, "finished") == Some(&ScriptValue::Bool(true))
    }
}
