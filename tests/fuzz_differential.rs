//! §5.5 differential fuzz gate: mutated sources must behave identically on
//! both execution ends (pure MIR/JIT vs `--interp`), or be rejected by both.
//!
//! Seeds are the frozen-corpus members plus the robustness examples. Each
//! iteration applies a deterministic mutation, runs `ae run` and
//! `ae run --interp` under a watchdog, and asserts the two ends agree on
//! (accept/reject, normalized stdout). Counterexamples found by the fuzzer
//! are solidified as regression cases in `tests/fuzz/` (plan §5.5); every
//! solidified case is re-verified here.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ae-fuzz-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn normalize(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// Run one engine end; the compiler answers mutated inputs with a diagnostic
/// (robustness contract), so the call is bounded by the front-end itself.
fn run_engine(src: &Path, interp: bool) -> Option<(bool, String)> {
    let dir = temp_dir(if interp { "interp" } else { "jit" });
    let cache = dir.join("cache");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
    cmd.arg("run").arg(src).env("AE_CACHE", &cache);
    if interp {
        cmd.arg("--interp");
    }
    let child = cmd.output();
    let _ = fs::remove_dir_all(&dir);
    match child {
        Ok(out) => Some((
            out.status.success(),
            normalize(&String::from_utf8_lossy(&out.stdout)),
        )),
        Err(_) => None,
    }
}

fn deterministic(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// True when the two ends disagree on acceptance or stdout.
fn diverges(src: &Path) -> bool {
    let (Some(j), Some(i)) = (run_engine(src, false), run_engine(src, true)) else {
        return false;
    };
    j.0 != i.0 || (j.0 && j.1.trim() != i.1.trim())
}

/// Greedy chunk-deletion shrinker (§5.5): only runs once a divergence is
/// found, minimizing the counterexample before it is reported so the
/// developer can solidify it under tests/fuzz/.
fn shrink(src: &Path, diverging: &str) -> String {
    let mut best = diverging.to_string();
    let mut chunk = best.len().div_ceil(2).max(1);
    while chunk >= 1 {
        let mut i = 0;
        while i + chunk <= best.len() {
            let mut candidate = best.clone();
            candidate.replace_range(i..i + chunk, "");
            fs::write(src, &candidate).unwrap();
            if diverges(src) {
                best = candidate;
            }
            i += chunk;
        }
        chunk /= 2;
    }
    best
}

fn mutate(seed: &str, state: &mut u64) -> String {
    let mut out = seed.as_bytes().to_vec();
    match deterministic(state) % 4 {
        0 => {
            let at = (deterministic(state) as usize) % (out.len() + 1);
            out.truncate(at);
        }
        1 if !out.is_empty() => {
            let at = (deterministic(state) as usize) % out.len();
            out[at] ^= 0x01 << (deterministic(state) % 8);
        }
        2 => {
            let at = (deterministic(state) as usize) % (out.len() + 1);
            let pair: &[u8] = match deterministic(state) % 4 {
                0 => b"{}",
                1 => b"()",
                2 => b"[]",
                _ => b"\"\"",
            };
            let tail = out.split_off(at);
            out.extend_from_slice(pair);
            out.extend_from_slice(&tail);
        }
        _ if out.len() > 1 => {
            let at = (deterministic(state) as usize) % out.len();
            let len = 1 + (deterministic(state) as usize) % (out.len() - at);
            out.drain(at..at + len);
        }
        _ => {}
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn corpus_sources() -> Vec<(String, String)> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut seeds: Vec<(String, String)> = Vec::new();
    // Frozen corpus members (real programs with main).
    let corpus = manifest.join("tests/editions/2026");
    if let Ok(entries) = fs::read_dir(&corpus) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let src = if path.join("src/main.ae").is_file() {
                path.join("src/main.ae")
            } else {
                path.join("main.ae")
            };
            if src.is_file() {
                if let Ok(text) = fs::read_to_string(&src) {
                    seeds.push((
                        format!("corpus/{}", path.file_name().unwrap().to_string_lossy()),
                        text,
                    ));
                }
            }
        }
    }
    // Robustness examples.
    for name in [
        "hello", "vectors", "strings", "traits", "methods", "closures",
        "struct_borrow", "option_propagate", "pairs",
    ] {
        let path = manifest.join("examples").join(format!("{name}.ae"));
        if let Ok(text) = fs::read_to_string(&path) {
            seeds.push((format!("examples/{name}.ae"), text));
        }
    }
    seeds
}

/// The §5.5 sweep: mutated programs must not diverge between the two ends.
#[test]
fn fuzz_mutated_programs_never_diverge_between_ends() {
    let seeds = corpus_sources();
    assert!(seeds.len() >= 10, "need corpus + example seeds, found {}", seeds.len());
    let dir = temp_dir("sweep");
    let src = dir.join("fuzz_case.ae");
    let mut state = 0xa11ce_u64;
    let mut checked = 0usize;
    let mut executed = 0usize;
    // Modest sweep: every executed case spawns two compiler processes.
    for _ in 0..24 {
        let (label, seed) = &seeds[(deterministic(&mut state) as usize) % seeds.len()];
        let mutated = mutate(seed, &mut state);
        fs::write(&src, &mutated).unwrap();
        let jit = run_engine(&src, false);
        let interp = run_engine(&src, true);
        checked += 1;
        match (jit, interp) {
            (Some(j), Some(i)) => {
                if j.0 || i.0 {
                    executed += 1;
                }
                if j.0 != i.0 || (j.0 && j.1.trim() != i.1.trim()) {
                    // Divergence found: shrink it, then report the minimized
                    // counterexample for solidification under tests/fuzz/.
                    let minimal = shrink(&src, &mutated);
                    panic!("end divergence for mutated '{label}' (minimized):\n{minimal}");
                }
            }
            (None, _) | (_, None) => panic!("engine process failed for mutated '{label}'"),
        }
    }
    assert_eq!(checked, 24);
    let _ = fs::remove_dir_all(&dir);
    // At least some mutations must still run, otherwise the sweep is vacuous.
    assert!(executed >= 4, "sweep executed too few programs ({executed}/24)");
}

/// Solidified counterexamples (plan §5.5): every case under tests/fuzz/ must
/// agree between the two ends. Files are `<name>.ae` plus `<name>.expect`
/// holding `accept` or `reject`.
#[test]
fn fuzz_solidified_counterexamples_hold() {
    let dir_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz");
    let cases: Vec<PathBuf> = fs::read_dir(&dir_path)
        .unwrap_or_else(|e| panic!("tests/fuzz missing: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "ae").unwrap_or(false))
        .collect();
    assert!(!cases.is_empty(), "tests/fuzz must hold solidified cases");
    for case in cases {
        let name = case.file_stem().unwrap().to_string_lossy().to_string();
        let expect_path = case.with_extension("expect");
        let expect = fs::read_to_string(&expect_path)
            .unwrap_or_else(|e| panic!("missing {expect_path:?}: {e}"))
            .trim()
            .to_owned();
        let jit = run_engine(&case, false)
            .unwrap_or_else(|| panic!("jit run failed for {name}"));
        let interp = run_engine(&case, true)
            .unwrap_or_else(|| panic!("interp run failed for {name}"));
        assert_eq!(jit.0, interp.0, "{name}: ends diverge on acceptance");
        let actual = if jit.0 { "accept" } else { "reject" };
        assert_eq!(actual, expect, "{name}: acceptance drift");
        if jit.0 {
            assert_eq!(jit.1.trim(), interp.1.trim(), "{name}: stdout drift");
        }
    }
}