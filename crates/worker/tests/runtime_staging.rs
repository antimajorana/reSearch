//! Exercise the real packaged Python staging path on Windows.
#![cfg(windows)]

#[allow(dead_code)]
mod support;

use std::path::Path;
use std::time::Instant;
use worker::stage::ensure_staged_runtime;

#[test]
fn runtime_staging_cold_and_warm() {
    let requested = std::env::var("RE_SEARCH_STAGE_SAMPLES");
    let Some(python) = support::python_exe() else {
        assert!(
            requested.is_err(),
            "runtime staging requires RE_SEARCH_PYTHON"
        );
        eprintln!("runtime staging requires RE_SEARCH_PYTHON pointing to the bundled Python");
        return;
    };
    let script = support::repo_root().join("python").join("worker.py");
    let samples = requested.map_or(1, |value| value.parse::<usize>().unwrap());
    assert!(samples > 0);
    for sample in 1..=samples {
        let sandbox = support::TempSandboxFixture::new(&format!("runtime-timing-{sample}"));
        assert!(!sandbox.data_dir.join("runtime").exists());
        let start = Instant::now();
        let cold = ensure_staged_runtime(&sandbox.data_dir, Path::new(&python), &script).unwrap();
        let cold_us = start.elapsed().as_micros();
        let marker = cold.root.join("ready.json");
        let marker_time = marker.metadata().unwrap().modified().unwrap();

        let start = Instant::now();
        let warm = ensure_staged_runtime(&sandbox.data_dir, Path::new(&python), &script).unwrap();
        let warm_us = start.elapsed().as_micros();
        assert_eq!(cold.root, warm.root);
        assert!(warm.python_exe.is_file() && warm.worker_script.is_file());
        assert_eq!(marker.metadata().unwrap().modified().unwrap(), marker_time);
        println!("runtime_stage sample={sample} cold_us={cold_us} warm_us={warm_us}");
    }
}
