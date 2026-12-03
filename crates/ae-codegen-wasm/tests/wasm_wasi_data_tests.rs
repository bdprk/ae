use ae_codegen_wasm::encode::WASM_MAGIC_AND_VERSION;
use ae_codegen_wasm::{
    DEFAULT_DATA_BASE, StaticDataPool, WASM_PAGE_SIZE, WasmEmitOptions, attach_static_data,
    decode_sleb128, decode_uleb128, emit_body_wasm_with_options, emit_body_wat_with_options,
    emit_wasm_with_options, emit_wat_with_options, encode_module, format_wat,
    lower_module_with_options,
};
use ae_mir::{
    AggregateKind, BasicBlockData, Body, ConstValue, Constant, LocalDecl, LocalId, LocalKind,
    Mutability, Operand, Place, Rvalue, Statement, StatementKind, Terminator, TerminatorKind,
};
use ae_ty::{IntTy, TyKind};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i32(v: i32) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I32),
        ConstValue::Int(i128::from(v)),
    ))
}

fn const_i64(v: i64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I64),
        ConstValue::Int(i128::from(v)),
    ))
}

fn parse_sections(wasm: &[u8]) -> Vec<(u8, &[u8])> {
    assert!(wasm.len() >= 8);
    assert_eq!(&wasm[0..8], &WASM_MAGIC_AND_VERSION);
    let mut sections = Vec::new();
    let mut pos = 8;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let (len, consumed) = decode_uleb128(&wasm[pos..]).expect("valid section length");
        pos += consumed;
        let end = pos + (len as usize);
        sections.push((id, &wasm[pos..end]));
        pos = end;
    }
    assert_eq!(pos, wasm.len(), "section lengths must sum to module size");
    sections
}

fn parse_exports(section: &[u8]) -> Vec<(String, u8, u32)> {
    let (count, mut pos) = decode_uleb128(section).expect("export count");
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (name_len, consumed) = decode_uleb128(&section[pos..]).expect("name len");
        pos += consumed;
        let name = std::str::from_utf8(&section[pos..pos + name_len as usize])
            .expect("utf8 export name")
            .to_owned();
        pos += name_len as usize;
        let kind = section[pos];
        pos += 1;
        let (index, idx_consumed) = decode_uleb128(&section[pos..]).expect("export index");
        pos += idx_consumed;
        out.push((name, kind, index as u32));
    }
    assert_eq!(pos, section.len());
    out
}

fn linear_memory_body(name: &str) -> Body {
    let mut body = Body::new(name, 0);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::ArrayOf(0, 2), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(1)),
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    vec![const_i32(1), const_i32(2)],
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(const_i32(42)),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    body
}

#[test]
fn memory_export_option_controls_binary_and_wat_export() {
    let body = linear_memory_body("main");

    // Default: export_memory = true
    let default_wasm = emit_body_wasm_with_options(&body, WasmEmitOptions::default()).unwrap();
    let default_sections = parse_sections(&default_wasm);
    let export_sec = default_sections
        .iter()
        .find(|(id, _)| *id == 7)
        .expect("export section")
        .1;
    let exports = parse_exports(export_sec);
    assert!(exports.contains(&("memory".to_owned(), 0x02, 0)));
    let default_wat = emit_body_wat_with_options(&body, WasmEmitOptions::default()).unwrap();
    assert!(default_wat.contains("(memory (export \"memory\") 1)"));

    // Disabled: export_memory = false
    let no_export_opts = WasmEmitOptions {
        export_memory: false,
        wasi_start: false,
    };
    let no_exp_wasm = emit_body_wasm_with_options(&body, no_export_opts).unwrap();
    let no_exp_sections = parse_sections(&no_exp_wasm);
    let no_exp_sec = no_exp_sections
        .iter()
        .find(|(id, _)| *id == 7)
        .expect("export section")
        .1;
    let no_exp_exports = parse_exports(no_exp_sec);
    assert!(!no_exp_exports.iter().any(|(name, _, _)| name == "memory"));
    let no_exp_wat = emit_body_wat_with_options(&body, no_export_opts).unwrap();
    assert!(no_exp_wat.contains("(memory 1)\n"));
    assert!(!no_exp_wat.contains("(export \"memory\")"));
}

#[test]
fn wasi_start_emits_wrapper_for_unit_and_i64_main() {
    let opts = WasmEmitOptions {
        export_memory: true,
        wasi_start: true,
    };

    // 1. main() -> ()
    let mut unit_main = Body::new("main", 0);
    unit_main.locals = vec![local(TyKind::Unit, LocalKind::ReturnPlace)];
    unit_main.basic_blocks = vec![BasicBlockData::new(
        Vec::new(),
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let unit_wasm = emit_wasm_with_options(std::slice::from_ref(&unit_main), opts).unwrap();
    let unit_sections = parse_sections(&unit_wasm);
    let unit_exports = parse_exports(unit_sections.iter().find(|(id, _)| *id == 7).unwrap().1);
    assert!(unit_exports.contains(&("main".to_owned(), 0x00, 0)));
    assert!(unit_exports.contains(&("_start".to_owned(), 0x00, 1)));

    let unit_wat = emit_wat_with_options(std::slice::from_ref(&unit_main), opts).unwrap();
    assert!(unit_wat.contains("(func $_start (;1;)\n    call 0\n  )\n"));
    assert!(unit_wat.contains("(export \"_start\" (func 1))"));

    // 2. main() -> i64 (must call main and drop the scalar result)
    let mut i64_main = Body::new("main", 0);
    i64_main.locals = vec![local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace)];
    i64_main.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::Use(const_i64(0)),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let i64_wasm1 = emit_wasm_with_options(std::slice::from_ref(&i64_main), opts).unwrap();
    let i64_wasm2 = emit_wasm_with_options(std::slice::from_ref(&i64_main), opts).unwrap();
    assert_eq!(i64_wasm1, i64_wasm2);

    let i64_wat = emit_wat_with_options(std::slice::from_ref(&i64_main), opts).unwrap();
    assert!(i64_wat.contains("(func $_start (;1;)\n    call 0\n    drop\n  )\n"));
    assert!(i64_wat.contains("(export \"_start\" (func 1))"));

    // 3. main(arg: i32) -> i32 (non-zero params: must NOT emit _start)
    let mut arg_main = Body::new("main", 1);
    arg_main.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
    ];
    arg_main.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1)))),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let arg_wat = emit_wat_with_options(&[arg_main], opts).unwrap();
    assert!(!arg_wat.contains("_start"));
}

#[test]
fn static_data_section_binary_wat_and_sp_above_data() {
    let body = linear_memory_body("main");
    let opts = WasmEmitOptions {
        export_memory: true,
        wasi_start: true,
    };
    let mut module = lower_module_with_options(&[body], opts).unwrap();

    let mut pool = StaticDataPool::new();
    let off1 = pool.intern(b"hello \"wasi\"\n\x00\xff", 4);
    let off2 = pool.intern(b"hello \"wasi\"\n\x00\xff", 4);
    let off3 = pool.intern(&[0xAB; 8], 16);
    assert_eq!(off1, DEFAULT_DATA_BASE);
    assert_eq!(off1, off2, "identical interned slices deduplicate");
    assert_eq!(off3 % 16, 0, "aligned to 16 bytes");
    assert!(off3 > off1);

    attach_static_data(&mut module, &pool, opts);
    assert_eq!(module.data.len(), 2);
    assert_eq!(module.globals[0].init, ae_codegen_wasm::encode::WasmInstr::I32Const(WASM_PAGE_SIZE as i32));

    let wasm = encode_module(&module);
    let sections = parse_sections(&wasm);
    let data_sec = sections
        .iter()
        .find(|(id, _)| *id == 11)
        .expect("Data section 0x0B must be present")
        .1;

    // Decode Data section: count=2, seg0 (mem=0, i32.const off1, end, len, bytes), seg1 (...)
    let (seg_count, mut pos) = decode_uleb128(data_sec).unwrap();
    assert_eq!(seg_count, 2);
    let (mem_idx, c) = decode_uleb128(&data_sec[pos..]).unwrap();
    pos += c;
    assert_eq!(mem_idx, 0);
    assert_eq!(data_sec[pos], 0x41);
    pos += 1;
    let (decoded_off1, c) = decode_sleb128(&data_sec[pos..]).unwrap();
    pos += c;
    assert_eq!(decoded_off1, i64::from(off1));
    assert_eq!(data_sec[pos], 0x0B);
    pos += 1;
    let (len1, c) = decode_uleb128(&data_sec[pos..]).unwrap();
    pos += c;
    assert_eq!(&data_sec[pos..pos + len1 as usize], b"hello \"wasi\"\n\x00\xff");

    let wat = format_wat(&module);
    assert!(wat.contains(&format!(
        "(data (i32.const {off1}) \"hello \\\"wasi\\\"\\n\\00\\ff\")"
    )));
    assert!(wat.contains(&format!(
        "(data (i32.const {off3}) \"\\ab\\ab\\ab\\ab\\ab\\ab\\ab\\ab\")"
    )));

    // Large static data (> 1 page) must bump $sp and memory initial_pages safely above data.
    let mut big_pool = StaticDataPool::new();
    let big_len = (WASM_PAGE_SIZE as usize) + 128;
    big_pool.intern(&vec![0x42; big_len], 16);
    attach_static_data(&mut module, &big_pool, opts);
    assert_eq!(
        module.globals[0].init,
        ae_codegen_wasm::encode::WasmInstr::I32Const((WASM_PAGE_SIZE * 2) as i32)
    );
    assert_eq!(module.memory.as_ref().unwrap().initial_pages, 2);
}
