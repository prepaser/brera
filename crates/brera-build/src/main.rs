use std::{env, fs, path::PathBuf, process::ExitCode};

use wasm_bindgen_cli_support::Bindgen;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let input = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/wasm32-unknown-unknown/release/brera_wasm.wasm"));
    let output = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("build/runtime/wasm"));
    if let Err(error) = fs::create_dir_all(&output).and_then(|_| {
        let mut bindgen = Bindgen::new();
        bindgen.input_path(&input);
        bindgen.web(true).map_err(std::io::Error::other)?;
        bindgen.typescript(true);
        bindgen.generate(&output).map_err(std::io::Error::other)
    }) {
        eprintln!("brera-build: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
