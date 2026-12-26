//! Zero-global-install `wasm-bindgen` ES module glue generator for `cc-client-wasm` (`S-36`).
//!
//! Invoked by `scripts/build-pwa-wasm.mjs` using exact lockstep `wasm-bindgen-cli-support = "=0.2.130"`
//! with zero C/C++ or `cmake` dependencies (`CS-10`).

use std::path::PathBuf;
use std::process::ExitCode;
use wasm_bindgen_cli_support::Bindgen;

#[derive(Debug, Clone, PartialEq, Eq)]
struct GenArgs {
    input: PathBuf,
    out_dir: PathBuf,
    out_name: String,
}

fn parse_args<I, S>(iter: I) -> Result<GenArgs, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args: Vec<String> = iter.into_iter().map(Into::into).collect();
    let mut input: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut out_name = "cc_client_wasm".to_owned();

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                i += 1;
                let val = require_value("--input", args.get(i))?;
                input = Some(PathBuf::from(val));
            }
            "--out-dir" => {
                i += 1;
                let val = require_value("--out-dir", args.get(i))?;
                out_dir = Some(PathBuf::from(val));
            }
            "--out-name" => {
                i += 1;
                out_name = require_value("--out-name", args.get(i))?;
            }
            "-h" | "--help" => {
                return Err(
                    "Usage: cc-wasm-gen --input <WASM_PATH> --out-dir <OUT_DIR> [--out-name <STEM>]"
                        .to_owned(),
                );
            }
            other => {
                return Err(format!("unknown flag for cc-wasm-gen: {other}"));
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| "missing required flag --input <WASM_PATH>".to_owned())?;
    let out_dir = out_dir.ok_or_else(|| "missing required flag --out-dir <OUT_DIR>".to_owned())?;
    Ok(GenArgs {
        input,
        out_dir,
        out_name,
    })
}

fn require_value(flag: &str, value: Option<&String>) -> Result<String, String> {
    let raw = value.ok_or_else(|| format!("{flag} requires a value"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{flag} must not be empty"));
    }
    Ok(trimmed.to_owned())
}

fn run(args: GenArgs) -> Result<(), String> {
    if !args.input.is_file() {
        return Err(format!(
            "input wasm file does not exist: {}",
            args.input.display()
        ));
    }
    std::fs::create_dir_all(&args.out_dir)
        .map_err(|e| format!("create out-dir {}: {e}", args.out_dir.display()))?;

    let mut bindgen = Bindgen::new();
    bindgen
        .input_path(&args.input)
        .web(true)
        .map_err(|e| format!("configure wasm-bindgen web target: {e}"))?
        .typescript(true)
        .remove_name_section(true)
        .remove_producers_section(true)
        .out_name(&args.out_name)
        .generate(&args.out_dir)
        .map_err(|e| format!("generate wasm-bindgen glue: {e}"))?;

    Ok(())
}

fn main() -> ExitCode {
    match parse_args(std::env::args()) {
        Ok(args) => match run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("cc-wasm-gen error: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("cc-wasm-gen usage error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_required_and_optional_flags() {
        let parsed = parse_args([
            "cc-wasm-gen",
            "--input",
            "target/wasm32-unknown-unknown/release/cc_client_wasm.wasm",
            "--out-dir",
            "apps/client/public/wasm",
            "--out-name",
            "cc_client_wasm",
        ])
        .expect("parse valid args");
        assert_eq!(
            parsed,
            GenArgs {
                input: PathBuf::from("target/wasm32-unknown-unknown/release/cc_client_wasm.wasm"),
                out_dir: PathBuf::from("apps/client/public/wasm"),
                out_name: "cc_client_wasm".to_owned(),
            }
        );
    }

    #[test]
    fn rejects_missing_or_empty_flags() {
        assert!(parse_args(["cc-wasm-gen"]).is_err());
        assert!(parse_args(["cc-wasm-gen", "--input", "a.wasm"]).is_err());
        assert!(parse_args(["cc-wasm-gen", "--input", "", "--out-dir", "out"]).is_err());
        assert!(parse_args(["cc-wasm-gen", "--input", "a.wasm", "--out-dir", "out", "--bogus"]).is_err());
    }
}
