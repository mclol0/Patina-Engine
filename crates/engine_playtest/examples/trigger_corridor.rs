//! Run the built-in 2D playtest from a shell; --profile includes bounded per-frame CPU timings.
use engine_playtest::corridor;
use serde_json::json;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let profile = match args.as_slice() {
        [] => false,
        [flag] if flag == "--profile" => true,
        _ => {
            eprintln!("Usage: trigger_corridor [--profile]");
            return ExitCode::FAILURE;
        }
    };
    match corridor::play(profile) {
        Ok((report, frames)) => {
            println!(
                "{}",
                json!({"scenario":corridor::NAME, "report":report, "frames":frames})
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", json!({"scenario":corridor::NAME, "error":error}));
            ExitCode::FAILURE
        }
    }
}
