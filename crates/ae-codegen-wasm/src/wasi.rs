//! WASI ABI helpers for emitting a `_start` entry wrapper.

use crate::encode::{FuncType, WasmExport, WasmFunc, WasmInstr};

/// Appends a WASI-compatible `_start` wrapper `() -> ()` if `main` exists with 0 parameters
/// and no `_start` export is already present.
pub(crate) fn maybe_append_wasi_start(
    types: &mut Vec<FuncType>,
    funcs: &mut Vec<WasmFunc>,
    exports: &mut Vec<WasmExport>,
) {
    if exports.iter().any(|exp| exp.name == "_start") {
        return;
    }

    let Some(main_export) = exports.iter().find(|exp| exp.name == "main") else {
        return;
    };
    let main_idx = main_export.func_index;
    let Some(main_func) = funcs.get(main_idx as usize) else {
        return;
    };
    if !main_func.params.is_empty() {
        return;
    }

    let mut body = vec![WasmInstr::Call(main_idx)];
    for _ in &main_func.results {
        body.push(WasmInstr::Drop);
    }

    let start_sig = FuncType {
        params: Vec::new(),
        results: Vec::new(),
    };
    let type_index = if let Some(pos) = types.iter().position(|t| t == &start_sig) {
        pos as u32
    } else {
        let idx = types.len() as u32;
        types.push(start_sig);
        idx
    };

    let start_func_idx = funcs.len() as u32;
    funcs.push(WasmFunc {
        name: "_start".to_owned(),
        type_index,
        params: Vec::new(),
        results: Vec::new(),
        locals: Vec::new(),
        body,
    });
    exports.push(WasmExport {
        name: "_start".to_owned(),
        func_index: start_func_idx,
    });
}
