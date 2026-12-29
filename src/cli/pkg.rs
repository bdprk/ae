use std::{ffi::OsString, path::{Path, PathBuf}};

use ae_compiler::frontend;

use crate::package;

use super::{Failure, USAGE};

pub(super) fn cmd_new(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() != 2 {
        return Err(Failure::usage(USAGE));
    }
    let directory = Path::new(&args[1]);
    package::create_project(directory)?;
    println!("created package in {}", directory.display());
    Ok(0)
}

pub(super) fn cmd_add(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() != 2 {
        return Err(Failure::usage(USAGE));
    }
    let manifest = package::discover_manifest()?;
    println!("{}", package::add_dependency(&manifest, Path::new(&args[1]))?);
    Ok(0)
}

pub(super) fn cmd_remove(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() != 2 {
        return Err(Failure::usage(USAGE));
    }
    let alias = args[1]
        .to_str()
        .ok_or(Failure::usage("dependency name must be UTF-8"))?;
    let manifest = package::discover_manifest()?;
    println!("{}", package::remove_dependency(&manifest, alias)?);
    Ok(0)
}

pub(super) fn cmd_init(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() > 2 {
        return Err(Failure::usage(USAGE));
    }
    let directory = args.get(1).map_or_else(|| PathBuf::from("."), PathBuf::from);
    package::init_project(&directory)?;
    println!("initialized package in {}", directory.display());
    Ok(0)
}

pub(super) fn cmd_vendor(args: &[OsString]) -> Result<u8, Failure> {
    let mut project: Option<PathBuf> = None;
    let mut directory = PathBuf::from("vendor");
    let mut at = 1;
    while at < args.len() {
        if args[at].to_str() == Some("--dir") {
            let Some(path) = args.get(at + 1) else {
                return Err(Failure::usage("vendor: --dir needs a path"));
            };
            directory = PathBuf::from(path);
            at += 2;
        } else if project.is_none() {
            project = Some(PathBuf::from(&args[at]));
            at += 1;
        } else {
            return Err(Failure::usage("usage: ae vendor [project] [--dir <vendor>]"));
        }
    }
    let input = match project {
        Some(project) => project,
        None => package::discover_manifest()?,
    };
    println!("{}", package::vendor_package(&input, &directory)?);
    Ok(0)
}

pub(super) fn cmd_publish(args: &[OsString]) -> Result<u8, Failure> {
    // `ae publish [project] --registry <dir>`: the v1 registry is a local
    // directory; HTTP transport is intentionally not part of this slice.
    let mut registry: Option<PathBuf> = None;
    let mut rest: Vec<&OsString> = Vec::new();
    let mut at = 1;
    while at < args.len() {
        let arg = args[at].to_str().unwrap_or_default();
        if arg == "--registry" {
            let Some(path) = args.get(at + 1) else {
                return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
            };
            registry = Some(PathBuf::from(path));
            at += 2;
        } else if arg.starts_with("--") {
            return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
        } else {
            rest.push(&args[at]);
            at += 1;
        }
    }
    let Some(registry) = registry else {
        return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
    };
    if rest.len() > 1 {
        return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
    }
    let input = match rest.first() {
        Some(input) => PathBuf::from(input),
        None => package::discover_manifest()?,
    };
    let manifest = package::manifest_path(&input).ok_or_else(|| {
        Failure::usage(format!("{} is not a package directory or ae.toml", input.display()))
    })?;
    // Resolve the package once so a broken manifest or dependency graph is
    // reported before anything is written to the registry.
    let _ = package::entry_path(&manifest)?;
    println!("{}", package::publish_archive(&manifest, &registry)?);
    Ok(0)
}

pub(super) fn cmd_update(args: &[OsString]) -> Result<u8, Failure> {
    let manifest = match &args[1..] {
        [] => package::discover_manifest()?,
        [input] => package::manifest_path(Path::new(input))
            .ok_or("expected a package directory or ae.toml")?,
        _ => return Err(Failure::usage(USAGE)),
    };
    package::update_lock(&manifest)?;
    Ok(0)
}

pub(super) fn cmd_deps(args: &[OsString]) -> Result<u8, Failure> {
    let manifest = match &args[1..] {
        [] => Some(package::discover_manifest()?),
        [input] => package::manifest_path(Path::new(input)),
        _ => return Err(Failure::usage(USAGE)),
    };
    let description = match manifest {
        Some(manifest) => package::describe_graph(&manifest)?,
        None => frontend::describe_path(Path::new(&args[1]))?,
    };
    print!("{description}");
    Ok(0)
}

pub(super) fn cmd_audit(args: &[OsString], offline: bool) -> Result<u8, Failure> {
    let mut dev = false;
    let mut project = None;
    for arg in &args[1..] {
        if arg == "--dev" {
            dev = true;
        } else if arg.to_string_lossy().starts_with('-') || project.is_some() {
            return Err(Failure::usage("usage: ae audit [project] [--offline] [--dev]"));
        } else {
            project = Some(package::manifest_path(Path::new(arg))
                .ok_or("expected a package directory or ae.toml")?);
        }
    }
    let manifest = match project {
        Some(path) => path,
        None => package::discover_manifest()?,
    };
    let (report, violations) = package::audit_graph(&manifest, package::EntryOptions { offline, dev })?;
    print!("{report}");
    Ok(u8::from(violations != 0))
}
