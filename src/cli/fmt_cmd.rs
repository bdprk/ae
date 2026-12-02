use std::{ffi::OsString, path::{Path, PathBuf}, time::Instant};

use ae_compiler::{fmt, frontend};

use crate::package;

use super::{collect_ae_files, timings_enabled, Failure, USAGE};

pub(super) fn cmd_vet(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() > 2 {
        return Err(Failure::usage("usage: ae vet [source.ae|project]"));
    }
    let input = match args.get(1) {
        Some(input) => PathBuf::from(input),
        None => package::discover_manifest()?,
    };
    let entry = package::entry_path(&input)?;
    let target = if input.is_dir() {
        input.join("src")
    } else if input.file_name().is_some_and(|name| name == "ae.toml") {
        input.parent().unwrap_or(Path::new(".")).join("src")
    } else {
        input.clone()
    };
    let files = if target.is_dir() {
        let mut files = Vec::new();
        collect_ae_files(&target, &mut files)?;
        files
    } else {
        vec![target]
    };
    let mut bad = 0usize;
    for file in &files {
        if fmt::fmt_check_path(file)? {
            eprintln!("would reformat {}", file.display());
            bad += 1;
        }
    }
    if bad > 0 {
        return Ok(1);
    }
    frontend::check_path_with_imports(&entry.path, &entry.imports)?;
    println!("vet: ok ({} file(s))", files.len());
    Ok(0)
}

pub(super) fn cmd_fmt(args: &[OsString]) -> Result<u8, Failure> {
    let mut check = false;
    let mut rest: Vec<&OsString> = Vec::new();
    for arg in args.iter().skip(1) {
        if arg.to_str() == Some("--check") {
            check = true;
        } else {
            rest.push(arg);
        }
    }
    if rest.len() != 1 {
        return Err(Failure::usage(USAGE));
    }
    let started = Instant::now();
    let target = Path::new(rest[0]);
    // A directory formats/checks every `.ae` file beneath it (one run for
    // a package tree); a file keeps the single-file behaviour.
    let files = if target.is_dir() {
        let mut files = Vec::new();
        collect_ae_files(target, &mut files)?;
        files.sort();
        files
    } else {
        vec![target.to_path_buf()]
    };
    if check {
        let mut would_change = 0usize;
        for path in &files {
            if fmt::fmt_check_path(path)? {
                eprintln!("would reformat {}", path.display());
                would_change += 1;
            }
        }
        if timings_enabled() {
            eprintln!(
                "ae timing: fmt_check_ms={:.3} (files={}, would_change={would_change})",
                started.elapsed().as_secs_f64() * 1000.0,
                files.len()
            );
        }
        return Ok(if would_change > 0 { 1 } else { 0 });
    }
    let mut any_changed = false;
    for path in &files {
        any_changed |= fmt::fmt_path(path)?;
    }
    if timings_enabled() {
        eprintln!(
            "ae timing: fmt_ms={:.3} (files={}, changed={any_changed})",
            started.elapsed().as_secs_f64() * 1000.0,
            files.len()
        );
    }
    Ok(0)
}
