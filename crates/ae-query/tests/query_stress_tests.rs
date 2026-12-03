#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ae_query::{CacheLoadStatus, FileId, QueryDb, QueryError, QueryKey, QueryKind};

fn unique_temp_path(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ae_query_hardening_{name}_{}_{}.bin",
        std::process::id(),
        nanos
    ))
}

fn check_key(id: u32) -> QueryKey {
    QueryKey {
        kind: QueryKind::CheckFile,
        file: FileId(id),
    }
}

/// Builds a deep diamond DAG rooted at `base_id`:
/// - `base_id + 0`: root module with public `api_0` and private `helper_0`.
/// - `layers` diamond layers of 3 nodes (`left`, `right`, `merge`), where every
///   node imports the root directly as well as its previous layer parents.
///
/// Returns all `FileId`s in topological order (root first, final sink last).
fn build_diamond_subgraph(db: &mut QueryDb, base_id: u32, layers: u32, tag: &str) -> Vec<FileId> {
    let mut ids = Vec::new();
    let root = FileId(base_id);
    db.set_source(
        root,
        format!("{tag}_0.ae"),
        format!(
            "pub fn {tag}_api_0(x: i64) -> i64 {{ return x + 1; }}\n\
             fn {tag}_helper_0(x: i64) -> i64 {{ return x * 2; }}\n"
        ),
    );
    ids.push(root);

    let mut prev_merge = base_id;
    let mut next_id = base_id + 1;

    for layer in 0..layers {
        let left = next_id;
        let right = next_id + 1;
        let merge = next_id + 2;
        next_id += 3;

        db.set_source(
            FileId(left),
            format!("{tag}_{left}.ae"),
            format!(
                "use \"{tag}_0.ae\";\n\
                 use \"{tag}_{prev_merge}.ae\";\n\
                 pub fn {tag}_api_{left}(x: i64) -> i64 {{ return x + {layer}; }}\n"
            ),
        );
        db.set_source(
            FileId(right),
            format!("{tag}_{right}.ae"),
            format!(
                "use \"{tag}_0.ae\";\n\
                 use \"{tag}_{prev_merge}.ae\";\n\
                 pub fn {tag}_api_{right}(x: i64) -> i64 {{ return x + {layer} + 1; }}\n"
            ),
        );
        db.set_source(
            FileId(merge),
            format!("{tag}_{merge}.ae"),
            format!(
                "use \"{tag}_0.ae\";\n\
                 use \"{tag}_{left}.ae\";\n\
                 use \"{tag}_{right}.ae\";\n\
                 pub fn {tag}_api_{merge}(x: i64) -> i64 {{ return x + {merge}; }}\n"
            ),
        );

        ids.push(FileId(left));
        ids.push(FileId(right));
        ids.push(FileId(merge));
        prev_merge = merge;
    }

    ids
}

fn check_all(db: &mut QueryDb, files: &[FileId]) {
    for &f in files {
        db.check_file(f)
            .unwrap_or_else(|e| panic!("check_file({f:?}) failed: {e}"));
    }
}

#[test]
fn multi_wave_edit_revert_cycles_on_deep_diamond_graph() {
    let mut db = QueryDb::new();
    // 5 diamond layers => 1 + 5 * 3 = 16 modules in a deep diamond chain.
    let files = build_diamond_subgraph(&mut db, 0, 5, "dia");
    let root = files[0];
    let sink = *files.last().expect("non-empty diamond graph");

    // Wave 0 (cold): all 16 modules compute once (plus ParseFile & PublicInterfaceFingerprint).
    check_all(&mut db, &files);
    let m0 = db.metrics();
    assert!(m0.recomputations >= 16);
    assert_eq!(m0.cache_misses, m0.recomputations);
    for &f in &files {
        assert_eq!(db.recompute_count(check_key(f.0)), 1);
    }
    let baseline_sink = db.check_file(sink).expect("warm sink check");
    let m_warm = db.metrics();
    assert_eq!(m_warm.recomputations, m0.recomputations);
    assert_eq!(m_warm.cache_hits, m0.cache_hits + 1);

    // Wave 1 (private-body + whitespace edit in root): early cutoff stops propagation.
    let rev_before_private = db.revision();
    db.set_source(
        root,
        "dia_0.ae",
        "pub fn dia_api_0(x: i64) -> i64 { let y = x + 1; return y; }\n\
         fn dia_helper_0(x: i64) -> i64 { return x * 99 + 7; }\n",
    );
    assert!(db.revision() > rev_before_private);
    check_all(&mut db, &files);
    let m1 = db.metrics();
    assert!(
        m1.early_cutoffs > m_warm.early_cutoffs,
        "expected early cutoff on private body edit: before={}, after={}",
        m_warm.early_cutoffs,
        m1.early_cutoffs
    );
    assert_eq!(db.recompute_count(check_key(root.0)), 2);
    for &f in &files[1..] {
        assert_eq!(
            db.recompute_count(check_key(f.0)),
            1,
            "downstream {f:?} must not recompute on private edit"
        );
    }

    // Wave 2 (public signature edit in root): invalidates all 15 downstream nodes.
    db.set_source(
        root,
        "dia_0.ae",
        "pub fn dia_api_0(x: i64) -> i32 { return 0; }\n\
         fn dia_helper_0(x: i64) -> i64 { return x * 99 + 7; }\n",
    );
    check_all(&mut db, &files);
    let m2 = db.metrics();
    assert_eq!(db.recompute_count(check_key(root.0)), 3);
    for &f in &files[1..] {
        assert_eq!(
            db.recompute_count(check_key(f.0)),
            2,
            "downstream {f:?} must recompute after public signature change"
        );
    }
    assert!(m2.cache_misses > m1.cache_misses);

    // Wave 3 (revert root back to original public signature): downstream recomputes once more
    // and converges back to the baseline sink fingerprint.
    db.set_source(
        root,
        "dia_0.ae",
        "pub fn dia_api_0(x: i64) -> i64 { return x + 1; }\n\
         fn dia_helper_0(x: i64) -> i64 { return x * 2; }\n",
    );
    check_all(&mut db, &files);
    let reverted_sink = db.check_file(sink).expect("reverted sink check");
    assert_eq!(reverted_sink.fingerprint, baseline_sink.fingerprint);
    for &f in &files[1..] {
        assert_eq!(db.recompute_count(check_key(f.0)), 3);
    }

    // Wave 4 (no-op set_source with identical text): revision does not advance, 100% cache hits.
    let rev_before_noop = db.revision();
    let m_before_noop = db.metrics();
    db.set_source(
        root,
        "dia_0.ae",
        "pub fn dia_api_0(x: i64) -> i64 { return x + 1; }\n\
         fn dia_helper_0(x: i64) -> i64 { return x * 2; }\n",
    );
    assert_eq!(db.revision(), rev_before_noop);
    check_all(&mut db, &files);
    let m_after_noop = db.metrics();
    assert_eq!(m_after_noop.recomputations, m_before_noop.recomputations);
    assert_eq!(m_after_noop.cache_misses, m_before_noop.cache_misses);
    assert_eq!(
        m_after_noop.cache_hits - m_before_noop.cache_hits,
        files.len() as u64
    );
}

#[test]
fn error_propagation_mid_query_and_clean_recovery_on_subsequent_revision() {
    let mut db = QueryDb::new();
    let branch_ok = build_diamond_subgraph(&mut db, 0, 2, "ok");
    check_all(&mut db, &branch_ok);

    // Build a dependent file that imports an unregistered FileId(100).
    let missing_root = FileId(100);
    let dep_mid = FileId(101);
    db.set_source(
        dep_mid,
        "dep_mid.ae",
        "pub fn mid(x: i64) -> i64 { return x + 1; }",
    );
    db.register_import(dep_mid, missing_root);

    // Mid-query failure propagates cleanly without poisoning unrelated cached branches.
    let err = db
        .check_file(dep_mid)
        .expect_err("expected UnknownFile error when imported root is missing");
    assert_eq!(err, QueryError::UnknownFile(missing_root));

    let before_ok = db.metrics();
    check_all(&mut db, &branch_ok);
    let after_ok = db.metrics();
    assert_eq!(after_ok.recomputations, before_ok.recomputations);
    assert_eq!(after_ok.cache_misses, before_ok.cache_misses);
    assert!(
        after_ok.cache_hits - before_ok.cache_hits >= branch_ok.len() as u64,
        "expected cache hits for all {} cached branch_ok files",
        branch_ok.len()
    );

    // Subsequent revision supplies the missing file; dependent recovers cleanly.
    let rev_before_fix = db.revision();
    db.set_source(
        missing_root,
        "missing_root.ae",
        "pub fn root_fn() -> i64 { return 42; }",
    );
    assert!(db.revision() > rev_before_fix);

    let summary = db
        .check_file(dep_mid)
        .expect("dep_mid should recover cleanly once missing_root is registered");
    assert_eq!(summary.file, dep_mid);
    assert_eq!(db.recompute_count(check_key(dep_mid.0)), 1);

    // Warm re-check hits cache.
    let m_before_warm = db.metrics();
    let summary_warm = db.check_file(dep_mid).expect("warm check after recovery");
    assert_eq!(summary_warm, summary);
    let m_after_warm = db.metrics();
    assert_eq!(m_after_warm.recomputations, m_before_warm.recomputations);
    assert_eq!(m_after_warm.cache_hits, m_before_warm.cache_hits + 1);
}

#[test]
fn independent_subgraph_edits_leave_unrelated_cached_branches_untouched() {
    let mut db = QueryDb::new();
    let sub_a = build_diamond_subgraph(&mut db, 0, 3, "sub_a");
    let sub_b = build_diamond_subgraph(&mut db, 50, 3, "sub_b");
    let sub_c = build_diamond_subgraph(&mut db, 100, 3, "sub_c");

    // Add a typed dependency in sub_c to exercise function_dependencies isolation as well.
    db.set_source(
        FileId(100),
        "sub_c_0.ae",
        "pub struct Token { id: i64 }\npub fn sub_c_api_0(x: i64) -> i64 { return x + 1; }\n",
    );
    let c_consumer = FileId(120);
    db.set_source(
        c_consumer,
        "sub_c_consumer.ae",
        "use \"sub_c_0.ae\";\nfn consume(t: Token) -> i64 { return 1; }\n",
    );

    check_all(&mut db, &sub_a);
    check_all(&mut db, &sub_b);
    check_all(&mut db, &sub_c);
    let fn_deps_c = db
        .function_dependencies(c_consumer)
        .expect("function_dependencies for sub_c_consumer");
    assert_eq!(fn_deps_c.edges.len(), 1);

    // Edit public signature in Subgraph A's root.
    db.set_source(
        sub_a[0],
        "sub_a_0.ae",
        "pub fn sub_a_api_0(x: i64, y: i64) -> i64 { return x + y; }\n\
         fn sub_a_helper_0(x: i64) -> i64 { return x * 2; }\n",
    );
    check_all(&mut db, &sub_a);
    check_all(&mut db, &sub_b);
    check_all(&mut db, &sub_c);
    let fn_deps_c_after_a = db
        .function_dependencies(c_consumer)
        .expect("function_dependencies after A edit");
    assert_eq!(fn_deps_c_after_a.fingerprint, fn_deps_c.fingerprint);

    for &f in &sub_a {
        assert_eq!(
            db.recompute_count(check_key(f.0)),
            2,
            "sub_a {f:?} should recompute"
        );
    }
    for &f in &sub_b {
        assert_eq!(
            db.recompute_count(check_key(f.0)),
            1,
            "sub_b {f:?} must stay cached"
        );
    }
    for &f in &sub_c {
        assert_eq!(
            db.recompute_count(check_key(f.0)),
            1,
            "sub_c {f:?} must stay cached"
        );
    }
    assert_eq!(
        db.recompute_count(QueryKey {
            kind: QueryKind::FunctionDependencies,
            file: c_consumer,
        }),
        1
    );

    // Edit private body in Subgraph B's root -> early cutoff in B, zero impact on A and C.
    let before_b = db.metrics();
    db.set_source(
        sub_b[0],
        "sub_b_0.ae",
        "pub fn sub_b_api_0(x: i64) -> i64 { return x + 1; }\n\
         fn sub_b_helper_0(x: i64) -> i64 { return x * 12345; }\n",
    );
    check_all(&mut db, &sub_a);
    check_all(&mut db, &sub_b);
    check_all(&mut db, &sub_c);
    let after_b = db.metrics();

    assert!(after_b.early_cutoffs > before_b.early_cutoffs);
    assert_eq!(db.recompute_count(check_key(sub_b[0].0)), 2);
    for &f in &sub_b[1..] {
        assert_eq!(db.recompute_count(check_key(f.0)), 1);
    }
    for &f in &sub_a {
        assert_eq!(db.recompute_count(check_key(f.0)), 2);
    }
    for &f in &sub_c {
        assert_eq!(db.recompute_count(check_key(f.0)), 1);
    }
}

#[test]
fn diamond_cache_roundtrip_preserves_early_cutoff_and_selective_invalidation() {
    let cache_path = unique_temp_path("diamond_roundtrip");
    let _ = std::fs::remove_file(&cache_path);

    let mut db = QueryDb::new();
    let sub_a = build_diamond_subgraph(&mut db, 0, 3, "ca");
    let sub_b = build_diamond_subgraph(&mut db, 50, 3, "cb");
    check_all(&mut db, &sub_a);
    check_all(&mut db, &sub_b);

    db.save_cache(&cache_path).expect("save_cache");
    let (mut loaded, status) = QueryDb::load_cache(&cache_path).expect("load_cache");
    assert_eq!(status, CacheLoadStatus::Loaded);
    assert_eq!(loaded.revision(), db.revision());

    // Warm pass on loaded DB has 0 recomputations and 100% cache hits.
    check_all(&mut loaded, &sub_a);
    check_all(&mut loaded, &sub_b);
    let m_loaded = loaded.metrics();
    assert_eq!(m_loaded.recomputations, 0);
    assert_eq!(m_loaded.cache_misses, 0);
    assert_eq!(m_loaded.cache_hits, (sub_a.len() + sub_b.len()) as u64);

    // Private edit on loaded DB triggers early cutoff; public edit invalidates only sub_a.
    loaded.set_source(
        sub_a[0],
        "ca_0.ae",
        "pub fn ca_api_0(x: i64) -> i64 { return x + 1; }\n\
         fn ca_helper_0(x: i64) -> i64 { return x * 777; }\n",
    );
    check_all(&mut loaded, &sub_a);
    check_all(&mut loaded, &sub_b);
    assert_eq!(loaded.recompute_count(check_key(sub_a[0].0)), 1);
    for &f in &sub_a[1..] {
        assert_eq!(loaded.recompute_count(check_key(f.0)), 0);
    }

    loaded.set_source(
        sub_a[0],
        "ca_0.ae",
        "pub fn ca_api_0(x: i64) -> i32 { return 0; }\n\
         fn ca_helper_0(x: i64) -> i64 { return x * 777; }\n",
    );
    check_all(&mut loaded, &sub_a);
    check_all(&mut loaded, &sub_b);
    for &f in &sub_a[1..] {
        assert_eq!(loaded.recompute_count(check_key(f.0)), 1);
    }
    for &f in &sub_b {
        assert_eq!(loaded.recompute_count(check_key(f.0)), 0);
    }

    let _ = std::fs::remove_file(&cache_path);
}
