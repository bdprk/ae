use super::*;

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
fn resolve_import_leaves_unmapped_std_paths_to_physical_resolution() {
    let base = std::env::temp_dir().join(format!("ae-compat-{}", std::process::id()));
    let package = base.join("checkout");
    let src = package.join("src");
    std::fs::create_dir_all(package.join("std").join("core")).unwrap();
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(package.join("Cargo.toml"), "").unwrap();
    let real = package.join("std").join("core").join("present.ae");
    std::fs::write(&real, "").unwrap();
    let file = src.join("main.ae");
    std::fs::write(&file, "").unwrap();

    let imports = PackageImports::new();
    // A physical std file resolves directly: the compat layer never shadows it.
    let resolved = imports.resolve_import(&file, &file, "std/core/present.ae").unwrap();
    assert_eq!(resolved, real);
    // An unmapped, absent std path falls back to the file-relative path.
    let missing = imports.resolve_import(&file, &file, "std/core/absent.ae").unwrap();
    assert_eq!(missing, src.join("std").join("core").join("absent.ae"));

    let _ = std::fs::remove_dir_all(base);
}
