//! JSON `ae check --json` recovery: parse diagnostics plus borrowck errors.

use super::loader::{
    collect_import_lex_errors, load_program_full, FrontendError, PackageImports, RecoveryState,
};
use super::*;
use ae_syntax::module::parse_use_headers;

pub fn check_path_diagnostics_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<(), FrontendError> {
    match load_program_full(path, true, imports) {
        Ok(loaded) => diagnostics_from_program(&loaded.program),
        Err(FrontendError::LexDiagnostics(first)) => {
            let recovered = collect_import_lex_errors(path, imports);
            if recovered.len() > first.len() && recovered.starts_with(&first) {
                Err(FrontendError::LexDiagnostics(recovered))
            } else {
                Err(FrontendError::LexDiagnostics(first))
            }
        }
        Err(error) => {
            let mut diagnostics = frontend_error_diagnostics(error);
            if let Some((program, recovered)) = recover_entry_program(path) {
                for diagnostic in recovered {
                    if !diagnostics.contains(&diagnostic) {
                        diagnostics.push(diagnostic);
                    }
                }
                if let Ok(borrowck) = super::mir_pure::program_borrowck_diagnostics(&program) {
                    diagnostics.extend(borrowck);
                }
            }
            diagnostics.sort_by_key(|diagnostic| {
                let parse_tail = diagnostic.message == "expected expression";
                diagnostic
                    .primary
                    .as_ref()
                    .map(|label| (label.span.line, parse_tail, label.span.column))
                    .unwrap_or((0, parse_tail, 0))
            });
            match diagnostics.len() {
                0 => Err(FrontendError::Legacy("compilation error".to_owned())),
                1 => Err(FrontendError::Diagnostic(diagnostics.pop().unwrap())),
                _ => Err(FrontendError::Diagnostics(diagnostics)),
            }
        }
    }
}

fn diagnostics_from_program(program: &Program) -> Result<(), FrontendError> {
    let mut diagnostics =
        super::mir_pure::program_borrowck_diagnostics(program).map_err(FrontendError::Legacy)?;
    if let Some(deferred) = program.ctx.take_deferred_stmt_error() {
        diagnostics.push(deferred.clone());
    }
    match diagnostics.len() {
        0 => Ok(()),
        1 => Err(FrontendError::Diagnostic(diagnostics.pop().unwrap())),
        _ => Err(FrontendError::Diagnostics(diagnostics)),
    }
}

fn frontend_error_diagnostics(error: FrontendError) -> Vec<ae_span::Diagnostic> {
    match error {
        FrontendError::Diagnostic(diagnostic) => vec![diagnostic],
        FrontendError::Diagnostics(diagnostics) | FrontendError::LexDiagnostics(diagnostics) => {
            diagnostics
        }
        FrontendError::Legacy(message) => vec![ae_span::Diagnostic {
            code: None,
            message,
            primary: None,
            secondary: Vec::new(),
            suggestions: Vec::new(),
        }],
    }
}

fn recover_entry_program(path: &Path) -> Option<(Program, Vec<ae_span::Diagnostic>)> {
    let source = std::fs::read_to_string(path).ok()?;
    let file = path.display().to_string();
    let tokens = Rc::new(ae_syntax::lex_diagnostic(&source).ok()?);
    let uses = parse_use_headers(&file, &source, tokens.as_ref()).ok()?;
    if !uses.paths.is_empty() {
        return None;
    }
    let mut shared: SharedFunctions = HashMap::new();
    let mut structs: Vec<StructDef> = prelude_payload_structs();
    let mut struct_names: HashMap<String, usize> = HashMap::new();
    let (mut enums, mut enum_names) = prelude_enums();
    let mut generics = prelude_generics();
    let mut ctx = CompileContext::new();
    types::seed_preset_result_instantiations(&mut generics, &enum_names, &ctx);
    let mut next_id = 0usize;
    let mut parser = make_parser(
        &file,
        &source,
        Rc::clone(&tokens),
        &mut shared,
        &mut structs,
        &mut struct_names,
        &mut enums,
        &mut enum_names,
        &mut generics,
        &mut ctx,
    );
    let declarations = parser.collect_functions(&mut next_id, uses.body_start).ok()?;
    let snapshot = RecoveryState::capture(&parser);
    let _ = declarations;
    let (diagnostics, functions) = snapshot.recover_functions(&file, &source, tokens);
    if functions.iter().filter(|function| function.is_main).count() != 1 {
        return None;
    }
    Some((
        Program {
            files: vec![functions],
            structs: snapshot.structs,
            enums: snapshot.enums,
            ctx: snapshot.ctx,
        },
        diagnostics,
    ))
}
