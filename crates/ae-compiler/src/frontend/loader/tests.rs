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
fn std_path_map_parses_comments_mappings_and_blanks() {
    let map = parse_std_path_map(
        "# comment\n\
         \n\
         std/std/base64.ae -> core/text/base64.ae\n\
           std/std/csv.ae -> core/text/csv.ae  \n\
         no-arrow line\n",
    );
    assert_eq!(map.len(), 2);
    assert_eq!(
        map.get("std/std/base64.ae").map(String::as_str),
        Some("core/text/base64.ae")
    );
    assert_eq!(
        map.get("std/std/csv.ae").map(String::as_str),
        Some("core/text/csv.ae")
    );
}

#[test]
fn historical_std_imports_resolve_to_current_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let file = root.join("examples/main.ae");
    let imports = PackageImports::new();
    for (old, target) in std_path_map() {
        let expected = root.join("std").join(target);
        assert!(expected.is_file(), "{old} points to missing {target}");
        let resolved = resolve_import(&file, &file, old, &imports).unwrap();
        assert_eq!(resolved, expected, "historical import {old}");
    }
}

#[test]
fn local_redirect_precedes_external_copy_but_never_shadows_local_file() {
    let base = std::env::temp_dir().join(format!("ae-redirect-{}", std::process::id()));
    let roots = [base.join("local"), base.join("external")];
    let old = "std/std/mcp_http.ae";
    let direct = roots[0].join("std/mcp_http.ae");
    let merged = roots[0].join("std/mcp.ae");
    for root in &roots {
        std::fs::create_dir_all(root.join("std")).unwrap();
    }
    std::fs::write(&merged, "").unwrap();
    std::fs::write(roots[1].join("std/mcp_http.ae"), "").unwrap();
    assert_eq!(resolve_std_import(old, roots.clone()), Some(merged));
    std::fs::write(&direct, "").unwrap();
    assert_eq!(resolve_std_import(old, roots), Some(direct));
    std::fs::remove_dir_all(base).unwrap();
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
    let resolved = resolve_import(&file, &file, "std/core/present.ae", &imports).unwrap();
    assert_eq!(resolved, real);
    // An unmapped, absent std path falls back to the file-relative path.
    let missing = resolve_import(&file, &file, "std/core/absent.ae", &imports).unwrap();
    assert_eq!(missing, src.join("std").join("core").join("absent.ae"));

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
