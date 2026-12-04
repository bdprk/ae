use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use ae_codegen_c::{EmitConfig, emit_body_c, emit_module_c};
use ae_layout::TargetSpec;
use ae_mir::{
    BasicBlockData, BinOp, Body, CastKind, ConstFloat, ConstValue, Constant, LocalDecl, LocalId,
    LocalKind, Mutability, Operand, Place, Rvalue, Statement, StatementKind, Terminator,
    TerminatorKind,
};
use ae_ty::{FloatTy, IntTy, TyKind};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("ae_codegen_prune_{prefix}_{pid}_{id}"));
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn find_c_compiler() -> String {
    if let Ok(cc) = std::env::var("CC")
        && !cc.trim().is_empty()
    {
        return cc;
    }
    for candidate in ["gcc", "cc", "clang"] {
        if Command::new(candidate).arg("--version").output().is_ok() {
            return candidate.to_owned();
        }
    }
    panic!("no C compiler found (tried CC, gcc, cc, clang)");
}

fn compile_and_run_c(c_source: &str, name: &str) -> Output {
    let dir = TempDirGuard::new(name);
    let c_path = dir.path.join("test.c");
    let exe_name = if cfg!(windows) { "test.exe" } else { "test" };
    let exe_path = dir.path.join(exe_name);

    fs::write(&c_path, c_source).expect("write generated C file");

    let cc = find_c_compiler();
    let compile = Command::new(&cc)
        .arg("-std=c11")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-Werror")
        .arg(&c_path)
        .arg("-o")
        .arg(&exe_path)
        .arg("-lm")
        .output()
        .expect("invoke C compiler");

    assert!(
        compile.status.success(),
        "C compilation failed for {name}:\nstdout:\n{}\nstderr:\n{}\n--- C SOURCE ---\n{c_source}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr),
    );

    Command::new(&exe_path)
        .output()
        .expect("execute compiled C binary")
}

fn config_with_main() -> EmitConfig {
    EmitConfig {
        target: TargetSpec::host(),
        emit_main_wrapper: true,
    }
}

fn assign(local: LocalId, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(Place::from_local(local), rvalue))
}

fn const_i64(v: i64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I64),
        ConstValue::Int(i128::from(v)),
    ))
}

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F64),
        ConstValue::Float(ConstFloat(v.to_bits())),
    ))
}

fn pure_arithmetic_body() -> Body {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(1),
                Rvalue::BinaryOp(BinOp::Mul, const_i64(6), const_i64(7)),
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    const_i64(5),
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    body
}

#[test]
fn pure_arithmetic_prunes_unused_runtime_and_is_deterministic() {
    let body = pure_arithmetic_body();

    let first_body = emit_body_c(&body, &EmitConfig::default()).expect("emit body");
    for _ in 0..3 {
        let again = emit_body_c(&body, &EmitConfig::default()).expect("re-emit body");
        assert_eq!(first_body, again, "emit_body_c output must be deterministic");
    }

    let cfg = config_with_main();
    let first_mod = emit_module_c(std::slice::from_ref(&body), &cfg).expect("emit module");
    for _ in 0..3 {
        let again = emit_module_c(std::slice::from_ref(&body), &cfg).expect("re-emit module");
        assert_eq!(first_mod, again, "emit_module_c output must be deterministic");
    }

    for required in ["ae_mul_i64(", "ae_add_i64(", "ae_fail_at("] {
        assert!(
            first_mod.contains(required),
            "referenced runtime symbol `{required}` must remain"
        );
    }

    for pruned in [
        "ae_str_release",
        "ae_str_from_cstr",
        "ae_map_put",
        "ae_maps_new",
        "ae_maps_put",
        "ae_pool_",
        "ae_task_trampoline",
        "ae_net_tcp_",
        "ae_thread_spawn_ctx",
        "ae_mutex_lock",
        "ae_add_i8(",
        "ae_f64_to_u8_trunc(",
    ] {
        assert!(
            !first_mod.contains(pruned),
            "unused runtime helper `{pruned}` should be pruned from pure arithmetic C11"
        );
    }

    let output = compile_and_run_c(&first_mod, "pure_arithmetic_prune");
    assert_eq!(output.status.code(), Some(47));
}

#[test]
fn string_drop_retains_transitive_string_runtime_and_prunes_unrelated() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(0), Rvalue::Use(const_i64(0))),
            Statement::new(StatementKind::Drop(Place::from_local(LocalId(1)))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let c_src = emit_module_c(std::slice::from_ref(&body), &config_with_main())
        .expect("emit string drop module");
    assert!(c_src.contains("ae_str_release("), "string release must be emitted");
    assert!(
        c_src.contains("ae_str"),
        "string type/runtime dependencies must be retained transitively"
    );

    for pruned in ["ae_pool_", "ae_net_tcp_", "ae_map_put", "ae_thread_spawn_ctx"] {
        assert!(
            !c_src.contains(pruned),
            "unrelated runtime helper `{pruned}` should stay pruned"
        );
    }

    let output = compile_and_run_c(&c_src, "string_drop_transitive");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn pool_local_retains_transitive_concurrency_runtime_and_compiles() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Pool, Mutability::Not, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(LocalId(0), Rvalue::Use(const_i64(0)))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let c_src = emit_module_c(std::slice::from_ref(&body), &config_with_main())
        .expect("emit pool local module");
    assert!(c_src.contains("typedef void (*ae_task_entry_fn)(void *);"));
    assert!(c_src.contains("ae_pool_task"));
    assert!(
        c_src.contains("ae_pool_state"),
        "pool state type must be retained"
    );

    for pruned in ["ae_net_tcp_", "ae_map_put", "ae_exec", "ae_f64_to_u8_trunc("] {
        assert!(
            !c_src.contains(pruned),
            "unrelated runtime helper `{pruned}` should stay pruned"
        );
    }

    let output = compile_and_run_c(&c_src, "pool_local_transitive");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn float_to_int_cast_retains_specific_trunc_helper_only() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Int(IntTy::U8), Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(1),
                Rvalue::Cast(CastKind::FloatToInt, const_f64(29.75), TyKind::Int(IntTy::U8)),
            ),
            assign(
                LocalId(0),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    TyKind::Int(IntTy::I64),
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let c_src = emit_module_c(std::slice::from_ref(&body), &config_with_main())
        .expect("emit float-to-u8 cast module");
    assert!(c_src.contains("ae_f64_to_u8_trunc("));
    assert!(c_src.contains("ae_trap("));

    for pruned in [
        "ae_f64_to_u16_trunc(",
        "ae_f64_to_i64_trunc(",
        "ae_pool_",
        "ae_str_release",
        "ae_map_put",
    ] {
        assert!(
            !c_src.contains(pruned),
            "unreferenced helper `{pruned}` should be pruned"
        );
    }

    let output = compile_and_run_c(&c_src, "float_to_u8_cast_prune");
    assert_eq!(output.status.code(), Some(29));
}
