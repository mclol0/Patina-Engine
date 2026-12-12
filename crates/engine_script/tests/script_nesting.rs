//! Deeply nested or endlessly recursive scripts fail with a diagnostic instead of overflowing
//! the stack. Scripts come from project files and ship in exported games, so a stack overflow
//! here would crash Studio, export, or the game.
#![forbid(unsafe_code)]

use engine_script::{
    BehaviorRegistry, CompileResult, ExecutionLimits, InteractionIntent, MAX_NESTING_DEPTH,
    ScriptRuntime, compile_pscript,
};
use std::collections::BTreeMap;

/// Run `f` on a 1 MiB stack: a browser's, and half of what a Rust worker thread gets. Wasm
/// has no threads here; its main stack is the linker's 1 MiB already.
#[cfg(target_family = "wasm")]
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    f()
}

/// Run `f` on a 1 MiB stack: a browser's, and half of what a Rust worker thread gets.
#[cfg(not(target_family = "wasm"))]
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("the thread overflowed its stack or panicked")
}

fn compile(body: String) -> CompileResult {
    let src = format!("object Deep\n  on interact(player)\n{body}\n  end\nend\n");
    on_small_stack(move || {
        compile_pscript(
            "deep.pscript",
            &src,
            &BehaviorRegistry::with_patina_defaults(),
        )
    })
}

fn too_deep(out: &CompileResult) -> bool {
    out.diagnostics
        .iter()
        .any(|d| d.code == "PS0001" && d.title == "Script nested too deeply")
}

#[test]
fn deeply_nested_source_is_a_syntax_error_not_a_stack_overflow() {
    // Every case fits the 256 KiB a scene may ship, so a game could load it.
    let n = 100_000;
    let cases = [
        format!("    let x = {}1{}", "(".repeat(n), ")".repeat(n)),
        format!("    let x = {}1", "-".repeat(2 * n)),
        format!("    let x = {}true", "not ".repeat(n / 2)),
        format!("    let x = 1{}", "+1".repeat(n)),
        format!("    let x = 1{}", "*1".repeat(n)),
        format!("    let x = true{}", " or true".repeat(n / 8)),
        format!("    let x = true{}", " and true".repeat(n / 8)),
        format!(
            "{}    say \"hi\" to player\n{}",
            "if true\n".repeat(20_000),
            "end\n".repeat(20_000)
        ),
    ];
    for body in cases {
        let preview = body.chars().take(24).collect::<String>();
        let out = compile(body);
        assert!(!out.is_ok(), "{preview}");
        assert!(too_deep(&out), "{preview}: {:?}", out.diagnostics.first());
        // One error, not one per level.
        assert_eq!(out.diagnostics.len(), 1, "{preview}: {:?}", out.diagnostics);
    }
}

#[test]
fn nesting_up_to_the_cap_still_compiles() {
    // Well inside the cap: ordinary scripts never notice it.
    let depth = usize::try_from(MAX_NESTING_DEPTH / 4).unwrap();
    let ok = [
        format!("    let x = {}1{}", "(".repeat(depth), ")".repeat(depth)),
        format!("    let x = 1{}", "+1".repeat(depth)),
        format!(
            "{}    say \"hi\" to player\n{}",
            "if true\n".repeat(depth),
            "end\n".repeat(depth)
        ),
    ];
    for body in ok {
        let out = compile(body);
        assert!(out.is_ok(), "{:?}", out.diagnostics.first());
    }
    // A file with many ordinary errors is not mistaken for a deep one.
    let errors = "    let = 1\n".repeat(400);
    let out = compile(errors);
    assert!(!too_deep(&out), "{:?}", out.diagnostics.first());
}

#[test]
fn endless_proc_recursion_is_a_runtime_error_not_a_stack_overflow() {
    let src = "object Deep\n  proc f() -> Int\n    return -f()\n  end\n  on interact(player)\n    let x = f()\n  end\nend\n";
    let compiled = compile_pscript(
        "deep.pscript",
        src,
        &BehaviorRegistry::with_patina_defaults(),
    );
    assert!(compiled.is_ok(), "{:?}", compiled.diagnostics);
    let artifact = compiled.artifact.expect("artifact");
    // A host may raise its limits; the stack must still hold.
    let out = on_small_stack(move || {
        let mut rt = ScriptRuntime::new().with_limits(ExecutionLimits {
            max_instructions: u32::MAX,
            max_call_depth: u32::MAX,
            ..ExecutionLimits::default()
        });
        rt.register_session("local", 3);
        rt.register_behavior(artifact);
        rt.spawn_instance(1, "deep.pscript", BTreeMap::new())
            .expect("spawn");
        rt.step_tick(
            0,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 1,
            }],
            None,
        )
    });
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code == "PS0201" && d.title == "Script nested too deeply"),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_source_past_the_size_cap_is_one_clear_error() {
    let cap = usize::try_from(engine_script::parser::MAX_SOURCE_BYTES).unwrap();
    let huge = format!("object Big\nend\n{}", " ".repeat(cap));
    let (ast, diags) = engine_script::parse_pscript(&huge);
    assert!(ast.is_none());
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].title, "Script too large");
    // At the cap itself the file still parses.
    let fits = format!("object Big\nend\n{}", " ".repeat(cap - 16));
    assert!(engine_script::parse_pscript(&fits).0.is_some());
}

#[test]
fn spans_are_fixed_width_in_saved_scripts() {
    // Pointer-width hard rule 3: spans are saved in compiled scripts and diagnostics.
    let span = engine_script::Span {
        start: u32::MAX - 1,
        end: u32::MAX,
        line: 1,
        col: 2,
        end_line: 3,
        end_col: 4,
    };
    let json = serde_json::to_string(&span).unwrap();
    assert_eq!(
        json,
        r#"{"start":4294967294,"end":4294967295,"line":1,"col":2,"end_line":3,"end_col":4}"#
    );
    assert_eq!(
        serde_json::from_str::<engine_script::Span>(&json).unwrap(),
        span
    );
    let past = json.replace("4294967295", "4294967296");
    assert!(serde_json::from_str::<engine_script::Span>(&past).is_err());
    // A span from another revision of the file reads as nothing, not a panic.
    assert_eq!(span.text("short"), None);
}
