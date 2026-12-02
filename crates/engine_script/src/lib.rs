//! Patina Script (`.pscript`) S1 compiler, lossless Cards <-> Text projection,
//! offline manual, and deterministic fixed-tick authoritative runtime (`SCRIPTING_DESIGN.md`).

#![forbid(unsafe_code)]

pub mod ast;
pub mod cards;
pub mod compiler;
pub mod parser;
pub mod runtime;
pub mod types;

pub use ast::ScriptFile;
pub use cards::{
    APPROACH_ANCHOR_TEMPLATE, APPROACH_SIGNPOST_TEMPLATE, EMPTY_SCRIPT_TEMPLATE,
    ERRAND_NOTICE_BOARD_TEMPLATE, EventCardGroup, MILESTONE_LEDGER_TEMPLATE,
    PRACTICE_TRIAL_TEMPLATE, RECONNECT_DIGEST_TEMPLATE, REST_WAYSTATION_TEMPLATE,
    ROSTER_GATE_TEMPLATE, STEWARD_TRIAL_TEMPLATE, SUPPLY_COUNTER_TEMPLATE, ScriptCard,
    ScriptCardKind, TALKING_CHARACTER_TEMPLATE, TOGGLE_MARKER_TEMPLATE, append_say_card_to_handler,
    apply_card_bool_toggle, apply_card_say_edit, build_cards_from_ast, escape_pscript_string,
};
pub use compiler::{
    CompileResult, CompiledBehavior, CompiledField, CompiledHandler, CompiledProc, CompiledVerb,
    PackageCompileResult, SUPPORTED_LANGUAGE_MAJOR, compile_package, compile_package_with_version,
    compile_pscript, compile_pscript_with_version,
};
pub use parser::parse_pscript;
pub use runtime::{
    ClientCueInbox, DialogueCue, ExecutionLimits, HostActionValidatorFn, HostQueryFn,
    InstanceRuntimeState, InteractionIntent, PatinaBehavior, PendingTimer, RuntimeCheckpoint,
    ScriptRuntime, StagedDomainCommand, TickOutcome, UiActionIntent, patina_behavior_descriptor,
};
pub use types::{
    AccessFootprint, ActionDescriptor, BehaviorRegistry, DiagnosticSeverity, ManualEntry,
    ParamSpec, QueryDescriptor, QuickFix, ScriptDiagnostic, ScriptProjectManifest, ScriptType,
    ScriptValue, Span, TriggerDescriptor, closest_match,
};
