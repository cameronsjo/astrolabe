//! Tinker CLI for the pure Context Library compiler (`astrolabe-protocol::context`).
//!
//! Usage:
//!   cargo run --manifest-path astrolabe/Cargo.toml -p astrolabe-protocol --example tinker_context -- \
//!     [--input <path>] [--profile home|work] [--now-ms <u64>] [--space <label>] [--model <id>]

use astrolabe_protocol::{CompileRequest, StudyProfile, compile_context_detailed};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

fn default_fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/context-v1.json")
}

fn usage() -> &'static str {
    "usage: tinker_context [--input <path>] [--profile home|work] [--now-ms <u64>] [--space <label>] [--model <id>]"
}

fn main() {
    let mut input_path = default_fixture_path();
    let mut profile_override: Option<StudyProfile> = None;
    let mut now_ms_override: Option<u64> = None;
    let mut space_override: Option<String> = None;
    let mut model_override: Option<String> = None;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => {
                let Some(val) = args.next() else {
                    eprintln!("missing value for --input\n{}", usage());
                    process::exit(2);
                };
                input_path = PathBuf::from(val);
            }
            "--profile" => {
                let Some(val) = args.next() else {
                    eprintln!("missing value for --profile\n{}", usage());
                    process::exit(2);
                };
                profile_override = match val.as_str() {
                    "home" => Some(StudyProfile::Home),
                    "work" => Some(StudyProfile::Work),
                    other => {
                        eprintln!("invalid --profile {other:?} (expected home or work)");
                        process::exit(2);
                    }
                };
            }
            "--now-ms" => {
                let Some(val) = args.next() else {
                    eprintln!("missing value for --now-ms\n{}", usage());
                    process::exit(2);
                };
                match val.parse::<u64>() {
                    Ok(n) => now_ms_override = Some(n),
                    Err(err) => {
                        eprintln!("invalid --now-ms {val:?}: {err}");
                        process::exit(2);
                    }
                }
            }
            "--space" => {
                let Some(val) = args.next() else {
                    eprintln!("missing value for --space\n{}", usage());
                    process::exit(2);
                };
                space_override = Some(val);
            }
            "--model" => {
                let Some(val) = args.next() else {
                    eprintln!("missing value for --model\n{}", usage());
                    process::exit(2);
                };
                model_override = Some(val);
            }
            "-h" | "--help" => {
                println!("{}", usage());
                return;
            }
            other => {
                eprintln!("unknown argument {other:?}\n{}", usage());
                process::exit(2);
            }
        }
    }

    let raw = match fs::read_to_string(&input_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to read {}: {err}", input_path.display());
            process::exit(1);
        }
    };
    let mut req: CompileRequest = match serde_json::from_str(&raw) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("failed to parse {}: {err}", input_path.display());
            process::exit(1);
        }
    };

    if let Some(p) = profile_override {
        req.profile = p;
    }
    if let Some(now) = now_ms_override {
        req.now_ms = now;
    }
    if let Some(space) = space_override {
        req.space = Some(space);
    }
    if let Some(model) = model_override {
        req.model = Some(model);
    }

    let compiled = match compile_context_detailed(&req) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("compile refused: {err}");
            process::exit(1);
        }
    };

    println!("=== Envelope ===");
    if compiled.text.is_empty() {
        println!("(empty — no blocks 1-6 selected)");
    } else {
        println!("{}", compiled.text);
    }

    println!("\n=== Blocks ({} total, {} bytes, digest {}) ===", compiled.blocks.len(), compiled.total_bytes, compiled.digest);
    println!("{:<22} {:>7} {:>9} {}", "KIND", "BYTES", "TRUNCATED", "DIGEST");
    for block in &compiled.blocks {
        println!(
            "{:<22} {:>7} {:>9} {}",
            block.kind.as_str(),
            block.bytes,
            block.truncated,
            block.digest
        );
    }

    println!("\n=== Excluded ({}) ===", compiled.excluded.len());
    println!("{:<32} {:<20} {}", "ID", "REASON", "DETAIL");
    for item in &compiled.excluded {
        println!(
            "{:<32} {:<20} {}",
            item.id,
            item.reason.as_str(),
            item.detail.as_deref().unwrap_or("")
        );
    }
}
