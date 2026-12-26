use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn make_parser<'a>(file: &str, source: &'a str, tokens: Rc<Vec<Token>>, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext) -> Parser<'a> {
    Parser {
        cursor: TokenCursor {
            file: file.to_owned(),
            source,
            tokens,
            shared_source: Rc::from(source),
            pos: 0,
        },
        bindings: BindingScope::default(),
        guards: ControlFlowGuards::default(),
        tables: LoweringTables {
            functions,
            structs,
            struct_names,
            enums,
            enum_names,
            generics,
            ctx,
            id_order: Vec::new(),
            pending: Vec::new(),
        },
        sig: FnSignatureContext::default(),
        legacy_borrow: LegacyBorrowState::default(),
    }
}
