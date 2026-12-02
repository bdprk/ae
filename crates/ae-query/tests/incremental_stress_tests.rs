use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ae_query::{CacheLoadStatus, FileId, QueryDb, QueryKey, QueryKind};

fn unique_temp_path(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ae_query_stress_{name}_{}_{}.bin",
        std::process::id(),
        nanos
    ))
}

fn check_key(id: u32) -> QueryKey {
    QueryKey { kind: QueryKind::CheckFile, file: FileId(id) }
}

fn build_100_module_graph(db: &mut QueryDb) {
    // Branch A (0..80): rooted at mod_0 with diamond dependencies throughout.
    db.set_source(
        FileId(0),
        "mod_0.ae",
        "pub fn api_0(x: i64) -> i64 { return x + 1; }\nfn helper_0(x: i64) -> i64 { return x * 2; }\n",
    );
    for i in 1..80u32 {
        let mut src = String::from("use \"mod_0.ae\";\n");
        if i >= 2 {
            src.push_str(&format!("use \"mod_{}.ae\";\n", i - 1));
        }
        if i >= 3 && i % 4 == 3 {
            src.push_str(&format!("use \"mod_{}.ae\";\n", i - 2));
        }
        src.push_str(&format!(
            "pub fn api_{i}(x: i64) -> i64 {{ return x + {i}; }}\n"
        ));
        db.set_source(FileId(i), format!("mod_{i}.ae"), src);
    }

    // Branch B (80..100): unrelated 20-module diamond DAG rooted at mod_80.
    db.set_source(
        FileId(80),
        "mod_80.ae",
        "pub fn api_80(x: i64) -> i64 { return x + 80; }\n",
    );
    for i in 81..100u32 {
        let mut src = format!("use \"mod_{}.ae\";\n", i - 1);
        if i >= 83 && i % 4 == 3 {
            src.push_str(&format!("use \"mod_{}.ae\";\n", i - 2));
        }
        src.push_str(&format!(
            "pub fn api_{i}(x: i64) -> i64 {{ return x + {i}; }}\n"
        ));
        db.set_source(FileId(i), format!("mod_{i}.ae"), src);
    }
}

fn check_all_100(db: &mut QueryDb) {
    for i in 0..100u32 {
        db.check_file(FileId(i))
            .unwrap_or_else(|e| panic!("check_file(mod_{i}) failed: {e}"));
    }
}

#[test]
fn p6_4_100_module_incremental_early_cutoff_and_cache_recovery() {
    let mut db = QueryDb::new();
    build_100_module_graph(&mut db);

    // (a) Cold pass computes all 100 modules.
    check_all_100(&mut db);
    let cold_metrics = db.metrics();
    assert_eq!(db.stats().check_executions, 100);
    assert!(cold_metrics.recomputations >= 100);
    assert_eq!(cold_metrics.cache_misses, cold_metrics.recomputations);
    for i in 0..100u32 {
        assert_eq!(db.recompute_count(check_key(i)), 1, "cold mod_{i}");
    }

    // (b) Warm no-op pass has 100% cache hits and 0 recomputations.
    let before_warm = db.metrics();
    check_all_100(&mut db);
    let after_warm = db.metrics();
    assert_eq!(after_warm.recomputations, before_warm.recomputations);
    assert_eq!(after_warm.cache_misses, before_warm.cache_misses);
    assert_eq!(after_warm.cache_hits - before_warm.cache_hits, 100);

    // (c) Editing a private function body in root module triggers early cutoff
    //     and 0 downstream dependent recomputations.
    let before_private = db.metrics();
    db.set_source(
        FileId(0),
        "mod_0.ae",
        "pub fn api_0(x: i64) -> i64 { return x + 1; }\nfn helper_0(x: i64) -> i64 { return x * 999 + 42; }\n",
    );
    check_all_100(&mut db);
    let after_private = db.metrics();
    assert!(
        after_private.early_cutoffs > before_private.early_cutoffs,
        "expected early_cutoffs >= 1 after private body edit, before={}, after={}",
        before_private.early_cutoffs,
        after_private.early_cutoffs,
    );
    assert_eq!(db.recompute_count(check_key(0)), 2);
    for i in 1..100u32 {
        assert_eq!(
            db.recompute_count(check_key(i)),
            1,
            "mod_{i} must not recompute on private body edit in mod_0"
        );
    }

    // (d) Editing a public function signature invalidates only transitive
    //     dependents (Branch A: 0..80), leaving unrelated Branch B (80..100) untouched.
    db.set_source(
        FileId(0),
        "mod_0.ae",
        "pub fn api_0(x: i64) -> i32 { return 0; }\nfn helper_0(x: i64) -> i64 { return x * 999 + 42; }\n",
    );
    check_all_100(&mut db);
    assert_eq!(db.recompute_count(check_key(0)), 3);
    for i in 1..80u32 {
        assert_eq!(
            db.recompute_count(check_key(i)),
            2,
            "dependent mod_{i} must recompute after public signature change in mod_0"
        );
    }
    for i in 80..100u32 {
        assert_eq!(
            db.recompute_count(check_key(i)),
            1,
            "unrelated mod_{i} must remain untouched"
        );
    }

    // (e) On-disk atomic cache save -> reload -> corrupt-byte recovery.
    let cache_path = unique_temp_path("100_modules");
    let _ = std::fs::remove_file(&cache_path);
    db.save_cache(&cache_path).expect("save_cache should succeed");

    let (mut loaded_db, status) = QueryDb::load_cache(&cache_path).expect("load_cache");
    assert_eq!(status, CacheLoadStatus::Loaded);
    assert_eq!(loaded_db.revision(), db.revision());

    check_all_100(&mut loaded_db);
    let loaded_metrics = loaded_db.metrics();
    assert_eq!(loaded_metrics.recomputations, 0);
    assert_eq!(loaded_metrics.cache_misses, 0);
    assert_eq!(loaded_metrics.cache_hits, 100);

    let mut bytes = std::fs::read(&cache_path).expect("read cache bytes");
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x5A;
    std::fs::write(&cache_path, &bytes).expect("write corrupted cache");
    let (_, corrupt_status) = QueryDb::load_cache(&cache_path).expect("load corrupted cache");
    assert_eq!(corrupt_status, CacheLoadStatus::CorruptedRecovered);

    let _ = std::fs::remove_file(&cache_path);
}
