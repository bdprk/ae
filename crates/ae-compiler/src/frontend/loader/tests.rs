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
