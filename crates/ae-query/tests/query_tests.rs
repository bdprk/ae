use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ae_query::{
    CacheLoadStatus, FileId, QueryDb, QueryError, QueryKey, QueryKind,
};

fn unique_temp_path(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ae_query_test_{name}_{}_{}.bin",
        std::process::id(),
        nanos
    ))
}

#[test]
fn m5_3_02_dependency_recording_captures_cross_file_edges() {
    let mut db = QueryDb::new();
    let file_a = FileId(1);
    let file_b = FileId(2);
    let file_c = FileId(3);

    db.set_source(
        file_a,
        "a.ae",
        "pub fn alpha(x: i64) -> i64 { return x + 1; }",
    );
    db.set_source(
        file_b,
        "b.ae",
        "use \"a.ae\";\npub fn beta(x: i64) -> i64 { return x; }",
    );
    db.set_source(
        file_c,
        "c.ae",
        "pub fn gamma() -> i64 { return 7; }",
    );
    db.register_import(file_b, file_c);

    let summary = db.check_file(file_b).expect("check_file(B) should succeed");
    assert_eq!(summary.file, file_b);
    assert_eq!(summary.imported_interfaces.len(), 2);

    let deps = db.dependencies_of(file_b);
    assert!(
        deps.contains(&QueryKey { kind: QueryKind::ParseFile, file: file_b }),
        "expected ParseFile(B) in dependencies_of(B): {deps:?}"
    );
    assert!(
        deps.contains(&QueryKey {
            kind: QueryKind::PublicInterfaceFingerprint,
            file: file_a,
        }),
        "expected PublicInterfaceFingerprint(A) from use header in dependencies_of(B): {deps:?}"
    );
    assert!(
        deps.contains(&QueryKey {
            kind: QueryKind::PublicInterfaceFingerprint,
            file: file_c,
        }),
        "expected PublicInterfaceFingerprint(C) from register_import in dependencies_of(B): {deps:?}"
    );
}

#[test]
fn m5_3_03_early_cutoff_on_private_body_and_whitespace_edits() {
    let mut db = QueryDb::new();
    let file_a = FileId(1);
    let file_b = FileId(2);

    db.set_source(
        file_a,
        "a.ae",
        r#"
// Public API
pub struct Point {
    x: i64,
    y: i64,
}

pub fn add(a: i64, b: i64) -> i64 {
    return a + b;
}

fn private_helper(v: i64) -> i64 {
    return v * 2;
}
"#,
    );
    db.set_source(
        file_b,
        "b.ae",
        "pub fn use_a() -> i64 { return 1; }",
    );
    db.register_import(file_b, file_a);

    let check_b_key = QueryKey { kind: QueryKind::CheckFile, file: file_b };
    let initial_iface_a = db
        .public_interface_fingerprint(file_a)
        .expect("interface A");
    let _ = db.check_file(file_b).expect("initial check B");
    assert_eq!(db.recompute_count(check_b_key), 1);

    // Edit private function body, public function body, and comments/whitespace in A.
    db.set_source(
        file_a,
        "a.ae",
        r#"
// Updated comment with extra whitespace
pub struct Point {
    x: i64,
    y: i64,
}

pub fn add(a: i64, b: i64) -> i64 {
    let temp = a + b;
    return temp + 0;
}

fn private_helper(v: i64) -> i64 {
    return v * 999 + 42;
}
"#,
    );

    let updated_iface_a = db
        .public_interface_fingerprint(file_a)
        .expect("interface A after private edit");
    assert_eq!(
        initial_iface_a, updated_iface_a,
        "public_interface_fingerprint(A) must be unchanged on private-body/comment edits"
    );

    let _ = db.check_file(file_b).expect("check B after private edit");
    assert_eq!(
        db.recompute_count(check_b_key),
        1,
        "early cutoff: check_file(B) must have 0 recomputations after private edit in A"
    );

    // Now change a public function signature in A.
    db.set_source(
        file_a,
        "a.ae",
        r#"
pub struct Point {
    x: i64,
    y: i64,
}

pub fn add(a: i64, b: i32) -> i64 {
    return a;
}
"#,
    );

    let sig_changed_iface_a = db
        .public_interface_fingerprint(file_a)
        .expect("interface A after public fn signature change");
    assert_ne!(initial_iface_a, sig_changed_iface_a);

    let _ = db.check_file(file_b).expect("check B after public fn sig change");
    assert_eq!(
        db.recompute_count(check_b_key),
        2,
        "public fn signature change in A must trigger check_file(B) recomputation"
    );

    // Now change a public struct field in A.
    db.set_source(
        file_a,
        "a.ae",
        r#"
pub struct Point {
    x: i64,
    z: i64,
}

pub fn add(a: i64, b: i32) -> i64 {
    return a;
}
"#,
    );

    let struct_changed_iface_a = db
        .public_interface_fingerprint(file_a)
        .expect("interface A after struct field change");
    assert_ne!(sig_changed_iface_a, struct_changed_iface_a);

    let _ = db.check_file(file_b).expect("check B after struct field change");
    assert_eq!(
        db.recompute_count(check_b_key),
        3,
        "public struct field change in A must trigger check_file(B) recomputation"
    );
}

#[test]
fn m5_3_05_06_atomic_cache_roundtrip_and_corruption_recovery() {
    let cache_path = unique_temp_path("roundtrip");
    let _ = std::fs::remove_file(&cache_path);

    let file_a = FileId(10);
    let file_b = FileId(20);

    let mut db = QueryDb::new();
    db.set_source(file_a, "a.ae", "pub fn foo() -> i64 { return 1; }");
    db.set_source(file_b, "b.ae", "pub fn bar() -> i64 { return 2; }");
    db.register_import(file_b, file_a);

    let expected_check = db.check_file(file_b).expect("check_file(B)");
    let expected_rev = db.revision();
    let expected_deps = db.dependencies_of(file_b);

    db.save_cache(&cache_path).expect("save_cache should succeed");

    // Round-trip load.
    let (mut loaded_db, status) = QueryDb::load_cache(&cache_path).expect("load_cache");
    assert_eq!(status, CacheLoadStatus::Loaded);
    assert_eq!(loaded_db.revision(), expected_rev);
    assert_eq!(loaded_db.dependencies_of(file_b), expected_deps);

    let loaded_check = loaded_db.check_file(file_b).expect("cached check_file(B)");
    assert_eq!(loaded_check, expected_check);
    assert_eq!(
        loaded_db.recompute_count(QueryKey { kind: QueryKind::CheckFile, file: file_b }),
        0,
        "loaded cache should serve check_file(B) without recomputing"
    );

    // Truncated file recovery.
    let raw_bytes = std::fs::read(&cache_path).expect("read saved cache");
    assert!(raw_bytes.len() > 20);
    std::fs::write(&cache_path, &raw_bytes[..raw_bytes.len() / 2]).expect("write truncated");
    let (_, trunc_status) = QueryDb::load_cache(&cache_path).expect("load truncated");
    assert_eq!(trunc_status, CacheLoadStatus::CorruptedRecovered);

    // Bit-flipped file recovery.
    let mut flipped = raw_bytes.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0xFF;
    std::fs::write(&cache_path, &flipped).expect("write bit-flipped");
    let (_, flip_status) = QueryDb::load_cache(&cache_path).expect("load bit-flipped");
    assert_eq!(flip_status, CacheLoadStatus::CorruptedRecovered);

    // Missing file recovery.
    let _ = std::fs::remove_file(&cache_path);
    let (_, missing_status) = QueryDb::load_cache(&cache_path).expect("load missing");
    assert_eq!(missing_status, CacheLoadStatus::NotFound);
}

#[test]
fn unknown_file_returns_structured_error_and_noop_set_source_keeps_revision() {
    let mut db = QueryDb::new();
    let missing = FileId(999);
    assert_eq!(db.check_file(missing), Err(QueryError::UnknownFile(missing)));
    assert_eq!(
        db.public_interface_fingerprint(missing),
        Err(QueryError::UnknownFile(missing))
    );

    let f = FileId(1);
    db.set_source(f, "m.ae", "pub fn x() -> i64 { return 0; }");
    let rev1 = db.revision();
    db.set_source(f, "m.ae", "pub fn x() -> i64 { return 0; }");
    assert_eq!(db.revision(), rev1);
}

// M5.3.03 acceptance test: change a public struct field from the ORIGINAL
// module and show the interface fingerprint changes, with the function
// signature and all other public declarations held constant. This is the
// dedicated proof the early-cutoff test above cannot give: it never compares
// the field-edited fingerprint back to the unmodified baseline, and no
// unrelated signature edit muddies the comparison here.
#[test]
fn m5_3_03_public_field_change_alters_interface_fingerprint() {
    let mut db = QueryDb::new();
    let file_a = FileId(1);

    db.set_source(
        file_a,
        "a.ae",
        "pub struct Point {\n    x: i64,\n    y: i64,\n}\n\npub fn add(a: i64, b: i64) -> i64 {\n    return a + b;\n}\n",
    );
    let before = db
        .public_interface_fingerprint(file_a)
        .expect("fingerprint of the original public surface");

    // Only the public struct field changes: y -> z. The public function
    // signature is byte-identical.
    db.set_source(
        file_a,
        "a.ae",
        "pub struct Point {\n    x: i64,\n    z: i64,\n}\n\npub fn add(a: i64, b: i64) -> i64 {\n    return a + b;\n}\n",
    );
    let after = db
        .public_interface_fingerprint(file_a)
        .expect("fingerprint after the public field change");
    assert_ne!(
        before, after,
        "changing a public struct field must change the interface fingerprint"
    );

    // A private-body edit in the same module must NOT change it.
    db.set_source(
        file_a,
        "a.ae",
        "pub struct Point {\n    x: i64,\n    z: i64,\n}\n\npub fn add(a: i64, b: i64) -> i64 {\n    let total = a + b;\n    return total + 0;\n}\n",
    );
    let private_edit = db
        .public_interface_fingerprint(file_a)
        .expect("fingerprint after a private-body edit");
    assert_eq!(
        after, private_edit,
        "private-body edits must leave the interface fingerprint unchanged"
    );
}

// M5.3.02: per-function dependency edges. A function whose parameter or
// return type spelling names a public declaration of an imported file
// records that file; a function whose signature names only builtin types
// records no edge. The query's dependency on the imported interface keeps
// early cutoff: a private body edit in the imported file does not recompute
// the edges, a public rename does.
#[test]
fn m5_3_02_function_level_edges_reference_imported_types() {
    let mut db = QueryDb::new();
    let file_a = FileId(1);
    let file_b = FileId(2);

    db.set_source(
        file_a,
        "a.ae",
        "pub struct Widget { size: i64 }\npub fn make() -> i64 { return 1; }",
    );
    db.set_source(
        file_b,
        "b.ae",
        "use \"a.ae\";\nfn uses_widget(w: Widget) -> i64 { return 1; }\nfn plain(x: i64) -> i64 { return x; }",
    );

    let key = QueryKey { kind: QueryKind::FunctionDependencies, file: file_b };
    let first = db.function_dependencies(file_b).expect("edges for B");
    assert_eq!(db.recompute_count(key), 1);
    let uses = first
        .edges
        .iter()
        .find(|(name, _)| name == "uses_widget")
        .unwrap_or_else(|| panic!("missing uses_widget edge: {:?}", first.edges));
    assert_eq!(uses.1, vec![file_a], "uses_widget must reference imported file A");
    assert!(
        !first.edges.iter().any(|(name, _)| name == "plain"),
        "plain names no imported type, so it must have no edge: {:?}",
        first.edges
    );

    // Private body edit in A: no public name changes, so the edge query is
    // not recomputed (early cutoff through the interface fingerprint).
    db.set_source(
        file_a,
        "a.ae",
        "pub struct Widget { size: i64 }\npub fn make() -> i64 { let t = 1; return t; }",
    );
    let again = db.function_dependencies(file_b).expect("edges for B after private edit");
    assert_eq!(db.recompute_count(key), 1, "private edit must not recompute edges");
    assert_eq!(again.fingerprint, first.fingerprint);

    // Renaming the public struct changes the interface fingerprint and the
    // edges: uses_widget no longer names a public declaration of A.
    db.set_source(
        file_a,
        "a.ae",
        "pub struct Gadget { size: i64 }\npub fn make() -> i64 { return 1; }",
    );
    let renamed = db.function_dependencies(file_b).expect("edges for B after rename");
    assert_eq!(db.recompute_count(key), 2, "public rename must recompute edges");
    assert!(
        !renamed.edges.iter().any(|(name, _)| name == "uses_widget"),
        "uses_widget names Widget, which is no longer public in A: {:?}",
        renamed.edges
    );
}

#[test]
fn implicit_imports_follow_late_sources_and_path_changes() {
    let mut db = QueryDb::new();
    let (entry, dep) = (FileId(1), FileId(2));
    db.set_source(entry, "main.ae", "use \"model.ae\"; fn read(x: Model) -> i64 { return 0; }");
    let model = "pub struct Model { key: i64 }";
    for (path, expected) in [("other.ae", 0), ("model.ae", 1), ("renamed.ae", 0)] {
        db.set_source(dep, path, model);
        assert_eq!(db.check_file(entry).unwrap().imported_interfaces.len(), expected, "{path}");
        assert_eq!(db.function_dependencies(entry).unwrap().edges.len(), expected, "{path}");
    }
}

#[test]
fn explicit_import_registration_invalidates_cached_function_edges() {
    let mut db = QueryDb::new();
    let (entry, dep) = (FileId(1), FileId(2));
    db.set_source(entry, "main.ae", "fn read(x: Model) -> i64 { return 0; }");
    db.set_source(dep, "model.ae", "pub struct Model { key: i64 }");
    assert!(db.function_dependencies(entry).unwrap().edges.is_empty());
    db.register_import(entry, dep);
    assert_eq!(db.function_dependencies(entry).unwrap().edges, vec![("read".into(), vec![dep])]);
}
