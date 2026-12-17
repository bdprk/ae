use super::*;
use super::std_roots::discover_std_root_from;

/// An import written with `..` may lexically start with the package root
/// while resolving outside it (the std library is imported this way from a
/// test package). Only the canonical path may choose the edition.
#[test]
fn edition_for_ignores_lexical_dotdot_paths() {
    let base = std::env::temp_dir().join(format!("ae-edition-for-{}", std::process::id()));
    let package_src = base.join("package").join("src");
    let outside = base.join("outside");
    std::fs::create_dir_all(&package_src).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let imported = outside.join("module.ae");
    std::fs::write(&imported, "").unwrap();
    let mut imports = PackageImports::new();
    imports.insert_package(package_src.clone(), Default::default(), Edition::E2026);

    let lexical = package_src.join("../../outside/module.ae");
    assert_eq!(imports.edition_for(&lexical), None);
    assert_eq!(imports.edition_for(&imported), None);
    assert_eq!(
        imports.edition_for(&package_src.join("main.ae")),
        Some(Edition::E2026)
    );

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn std_root_discovery_walks_from_a_nested_build_directory() {
    let base = std::env::temp_dir().join(format!("ae-std-root-{}", std::process::id()));
    let nested = base.join("target").join("debug").join("deps");
    std::fs::create_dir_all(base.join("std").join("core")).unwrap();
    std::fs::create_dir_all(&nested).unwrap();

    assert_eq!(discover_std_root_from(&nested), Some(base.join("std")));

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_package_manifest_selects_the_checkout_std_tree() {
    let base = std::env::temp_dir().join(format!("ae-local-std-{}", std::process::id()));
    let package = base.join("checkout");
    let nested = package.join("tests").join("run");
    std::fs::create_dir_all(package.join("std").join("core")).unwrap();
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(package.join("Cargo.toml"), "").unwrap();

    assert_eq!(local_std_root(&nested), Some(package.join("std")));

    let _ = std::fs::remove_dir_all(base);
}
