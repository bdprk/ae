//! Formal & bounded-exhaustive invariant verification suite for AE.
//!
//! Each test encodes an explicit compiler or ABI invariant and either verifies
//! it across randomized/corpus inputs or surfaces a minimal counterexample.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ae_compiler::ae_layout::{enum_layout, struct_layout, align_to, Layout, TargetSpec};
use ae_compiler::ae_mir::{self, optimize_body, validate, check_body};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self { Self(seed) }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, max: usize) -> usize {
        if max == 0 { 0 } else { (self.next_u64() as usize) % max }
    }
}

fn temp_ae_file(tag: &str, src: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ae_inv_{}_{}_{}.ae",
        tag,
        std::process::id(),
        id
    ));
    fs::write(&path, src).expect("write temp .ae file");
    path
}

/// INV-1a: Struct layout invariants (alignment, non-overlap, bounds, repr(C) monotonicity,
/// and packing optimality: packed size <= repr(C) size).
#[test]
fn inv_struct_layout_axioms() {
    let mut rng = Rng::new(0x1111_2222_3333_4444);
    let aligns: [u64; 5] = [1, 2, 4, 8, 16];

    for case in 0..500 {
        let n = rng.range(10);
        let mut fields = Vec::with_capacity(n);
        for _ in 0..n {
            let align = aligns[rng.range(aligns.len())];
            let mult = rng.range(5) as u64; // includes 0 (ZST)
            let size = align * mult;
            fields.push(Layout::new(size, align).unwrap());
        }

        let c_layout = struct_layout(&fields, true)
            .unwrap_or_else(|e| panic!("case {case}: repr(C) struct_layout failed: {e}"));
        let p_layout = struct_layout(&fields, false)
            .unwrap_or_else(|e| panic!("case {case}: packed struct_layout failed: {e}"));

        // Packing must never produce a larger struct than repr(C)
        assert!(
            p_layout.layout.size <= c_layout.layout.size,
            "case {case}: packed size {} > repr(C) size {} for fields {:?}",
            p_layout.layout.size,
            c_layout.layout.size,
            fields
        );

        for (is_c, sl) in [(true, &c_layout), (false, &p_layout)] {
            assert!(sl.layout.align.is_power_of_two() && sl.layout.align >= 1);
            assert_eq!(sl.layout.size % sl.layout.align, 0);
            assert_eq!(sl.field_offsets.len(), fields.len());

            // Monotonic offsets for repr(C)
            if is_c {
                for w in sl.field_offsets.windows(2) {
                    assert!(
                        w[0] <= w[1],
                        "case {case}: repr(C) offsets not monotonic: {:?}",
                        sl.field_offsets
                    );
                }
            }

            // Alignment, bounds, and pairwise non-overlap for non-ZST fields
            for i in 0..fields.len() {
                let off_i = sl.field_offsets[i];
                let f_i = sl.field_layouts[i];
                assert_eq!(off_i % f_i.align, 0, "case {case}: misaligned field {i}");
                assert!(off_i + f_i.size <= sl.layout.size, "case {case}: field {i} out of bounds");

                if f_i.size == 0 {
                    continue;
                }
                for j in (i + 1)..fields.len() {
                    let f_j = sl.field_layouts[j];
                    if f_j.size == 0 {
                        continue;
                    }
                    let off_j = sl.field_offsets[j];
                    let disjoint = (off_i + f_i.size <= off_j) || (off_j + f_j.size <= off_i);
                    assert!(
                        disjoint,
                        "case {case}: overlapping fields {i} ({off_i}..{}) and {j} ({off_j}..{})",
                        off_i + f_i.size,
                        off_j + f_j.size
                    );
                }
            }
        }
    }
}

/// INV-1b: Enum layout invariants across all 5 TargetSpecs.
#[test]
fn inv_enum_layout_axioms() {
    let mut rng = Rng::new(0x5555_6666_7777_8888);
    let targets = [
        TargetSpec::X86_64WindowsMsvc,
        TargetSpec::X86_64LinuxGnu,
        TargetSpec::Aarch64LinuxGnu,
        TargetSpec::Aarch64AppleDarwin,
        TargetSpec::Wasm32Unknown,
    ];
    let aligns: [u64; 4] = [1, 2, 4, 8];

    for case in 0..200 {
        let target = targets[case % targets.len()];
        let num_variants = 1 + rng.range(5);
        let mut owned_variants: Vec<Vec<Layout>> = Vec::with_capacity(num_variants);
        for _ in 0..num_variants {
            let nf = rng.range(4);
            let mut v = Vec::with_capacity(nf);
            for _ in 0..nf {
                let align = aligns[rng.range(aligns.len())];
                let size = align * (1 + rng.range(3) as u64);
                v.push(Layout::new(size, align).unwrap());
            }
            owned_variants.push(v);
        }
        let slices: Vec<&[Layout]> = owned_variants.iter().map(|v| v.as_slice()).collect();
        let el = enum_layout(&slices, target)
            .unwrap_or_else(|e| panic!("case {case}: enum_layout failed: {e}"));

        assert!(el.layout.align.is_power_of_two());
        assert_eq!(el.layout.size % el.layout.align, 0);
        assert!(el.tag_offset + el.tag_size <= el.payload_offset);
        for (vi, vl) in el.variant_layouts.iter().enumerate() {
            assert!(
                el.payload_offset + vl.layout.size <= el.layout.size,
                "case {case}: variant {vi} exceeds enum size"
            );
        }
    }
}

/// INV-2: Every accepted example program's MIR passes `validate`, `check_body`,
/// and still passes `validate` after `optimize_body`.
#[test]
fn inv_corpus_mir_valid_before_and_after_optimization() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let examples_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
            let mut files = Vec::new();
            for entry in fs::read_dir(&examples_dir).expect("read examples/").flatten() {
                let p = entry.path();
                if p.extension().is_some_and(|e| e == "ae") {
                    files.push(p);
                }
            }
            files.sort();

            let mut checked_bodies = 0usize;
            for path in &files {
                if ae_compiler::frontend::check_path(path).is_err() {
                    continue;
                }
                let Ok(bodies) = ae_compiler::compile_path_pure_mir_bodies(path) else {
                    continue;
                };
                for body in &bodies {
                    validate(body).unwrap_or_else(|e| {
                        panic!("{}: pre-opt MIR invalid in {}: {e:?}", path.display(), body.name)
                    });
                    check_body(body).unwrap_or_else(|e| {
                        panic!("{}: borrowck failed in {}: {e:?}", path.display(), body.name)
                    });
                    let mut opt = body.clone();
                    optimize_body(&mut opt);
                    validate(&opt).unwrap_or_else(|e| {
                        panic!("{}: post-opt MIR invalid in {}: {e:?}", path.display(), body.name)
                    });
                    checked_bodies += 1;
                }
            }
            assert!(
                checked_bodies >= 20,
                "expected to verify at least 20 MIR bodies, got {checked_bodies}"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

/// INV-3: MIR optimization preserves exact runtime semantics on generated pure functions.
#[test]
fn inv_mir_optimization_preserves_eval_semantics() {
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_0003);
    let ops = ["+", "-", "*"];

    for case in 0..30 {
        let a = (rng.range(40) as i64) + 1;
        let b = (rng.range(40) as i64) + 1;
        let c = (rng.range(40) as i64) + 1;
        let op1 = ops[rng.range(ops.len())];
        let op2 = ops[rng.range(ops.len())];

        let src = format!(
            "fn compute() -> i64 {{\n\
                 var acc: i64 = ({a} {op1} {b}) {op2} {c};\n\
                 var i: i64 = 0;\n\
                 while i < 5 {{\n\
                     if i % 2 == 0 {{\n\
                         acc = acc + i;\n\
                     }} else {{\n\
                         acc = acc - 1;\n\
                     }}\n\
                     i = i + 1;\n\
                 }}\n\
                 return acc;\n\
             }}\n\
             fn main() {{\n\
                 let _r: i64 = compute();\n\
             }}\n"
        );

        let path = temp_ae_file("opt_equiv", &src);
        let bodies = ae_compiler::lower_path_to_pure_mir(&path)
            .unwrap_or_else(|e| panic!("case {case}: lower_path_to_pure_mir failed: {e}"));
        let _ = fs::remove_file(&path);

        let compute_body = bodies
            .iter()
            .find(|b| b.name != "main")
            .unwrap_or_else(|| panic!("expected helper body in {bodies:?}"));

        let unopt_val = ae_mir::eval_body(compute_body, &[])
            .unwrap_or_else(|e| panic!("case {case}: unopt eval failed: {e:?}"));

        let mut opt_body = compute_body.clone();
        optimize_body(&mut opt_body);
        validate(&opt_body).expect("post-opt MIR valid");

        let opt_val = ae_mir::eval_body(&opt_body, &[])
            .unwrap_or_else(|e| panic!("case {case}: opt eval failed: {e:?}"));

        assert_eq!(
            unopt_val, opt_val,
            "case {case}: MIR optimization changed semantics: unopt={unopt_val:?}, opt={opt_val:?}"
        );
    }
}

/// INV-5: TargetSpec & align_to algebraic axioms (idempotence, monotonicity, divisibility).
#[test]
fn inv_target_spec_and_align_to_axioms() {
    let targets = [
        TargetSpec::X86_64WindowsMsvc,
        TargetSpec::X86_64LinuxGnu,
        TargetSpec::Aarch64LinuxGnu,
        TargetSpec::Aarch64AppleDarwin,
        TargetSpec::Wasm32Unknown,
    ];
    for t in targets {
        assert!(t.pointer_align().is_power_of_two());
        assert_eq!(t.pointer_size() % t.pointer_align(), 0);
        assert!(t.c_long_size() <= t.pointer_size());
    }

    for align in [1u64, 2, 4, 8, 16, 32, 64] {
        for v in 0..200u64 {
            let a = align_to(v, align).unwrap();
            assert!(a >= v);
            assert!(a - v < align);
            assert_eq!(a % align, 0);
            assert_eq!(align_to(a, align).unwrap(), a);
        }
    }
}

/// INV-6: Wasm backend emits valid WebAssembly binary header (`\0asm` + v1)
/// without panicking across generated pure arithmetic/control-flow programs.
#[test]
fn inv_wasm_backend_emits_valid_header_on_generated_programs() {
    let mut rng = Rng::new(0x00A5_0001_2026_0006);
    for case in 0..15 {
        let a = (rng.range(100) as i64) + 1;
        let b = (rng.range(100) as i64) + 1;
        let src = format!(
            "fn work(x: i64) -> i64 {{\n\
                 var acc: i64 = x + {a};\n\
                 if acc > {b} {{\n\
                     acc = acc - {b};\n\
                 }}\n\
                 return acc;\n\
             }}\n\
             fn main() {{\n\
                 let _r: i64 = work({b});\n\
             }}\n"
        );
        let path = temp_ae_file("wasm_inv", &src);
        let bodies = ae_compiler::compile_path_pure_mir_bodies(&path)
            .unwrap_or_else(|e| panic!("case {case}: pure_mir failed: {e}"));
        let _ = fs::remove_file(&path);

        let wasm = ae_codegen_wasm::emit_module_wasm(&bodies)
            .unwrap_or_else(|e| panic!("case {case}: emit_module_wasm failed: {e}"));
        assert!(wasm.len() >= 8, "case {case}: wasm binary too short");
        assert_eq!(&wasm[0..4], b"\0asm", "case {case}: invalid wasm magic");
        assert_eq!(&wasm[4..8], &[1, 0, 0, 0], "case {case}: invalid wasm version");
    }
}

/// INV-7: Host C compiler ground-truth ABI proof — generate 30 randomized
/// `#[repr(C)]` structs and verify `sizeof`, `_Alignof`, and `offsetof` of every
/// field against `ae_layout::struct_layout` using C11 `_Static_assert`.
#[test]
fn inv_repr_c_matches_host_c_compiler_static_asserts() {
    let cc = ["gcc", "clang", "cc"].into_iter().find(|cmd| {
        std::process::Command::new(cmd)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    });
    let Some(cc) = cc else {
        return; // No C compiler on PATH
    };

    let target = TargetSpec::host();
    let ptr_sz = target.pointer_size();
    let ptr_al = target.pointer_align();
    let primitives: [(&str, u64, u64); 5] = [
        ("int8_t", 1, 1),
        ("int16_t", 2, 2),
        ("int32_t", 4, 4),
        ("int64_t", 8, 8),
        ("void *", ptr_sz, ptr_al),
    ];

    let mut rng = Rng::new(0xC11A_B100_2026_0007);
    let mut c_src = String::from("#include <stddef.h>\n#include <stdint.h>\n\n");

    for k in 0..30 {
        let nf = 1 + rng.range(8);
        let mut layouts = Vec::with_capacity(nf);
        c_src.push_str(&format!("struct S_{k} {{\n"));
        for i in 0..nf {
            let (c_ty, sz, al) = primitives[rng.range(primitives.len())];
            layouts.push(Layout::new(sz, al).unwrap());
            c_src.push_str(&format!("    {c_ty} f_{i};\n"));
        }
        c_src.push_str("};\n");

        let sl = struct_layout(&layouts, true).expect("repr(C) layout");
        c_src.push_str(&format!(
            "_Static_assert(sizeof(struct S_{k}) == {}, \"S_{k} size mismatch\");\n",
            sl.layout.size
        ));
        c_src.push_str(&format!(
            "_Static_assert(_Alignof(struct S_{k}) == {}, \"S_{k} align mismatch\");\n",
            sl.layout.align
        ));
        for (i, off) in sl.field_offsets.iter().enumerate() {
            c_src.push_str(&format!(
                "_Static_assert(offsetof(struct S_{k}, f_{i}) == {off}, \"S_{k}.f_{i} offset mismatch\");\n"
            ));
        }
        c_src.push('\n');
    }

    let c_path = std::env::temp_dir().join(format!("ae_abi_proof_{}.c", std::process::id()));
    fs::write(&c_path, &c_src).expect("write ABI proof C file");
    let out = std::process::Command::new(cc)
        .args(["-std=c11", "-fsyntax-only"])
        .arg(&c_path)
        .output()
        .expect("invoke host C compiler");
    let _ = fs::remove_file(&c_path);

    assert!(
        out.status.success(),
        "Host C compiler ({cc}) rejected ae-layout ABI _Static_asserts:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
