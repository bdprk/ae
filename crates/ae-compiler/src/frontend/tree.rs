//! The lowered statement tree, printed as text (`ae emit-tree`).
//!
//! A readable dump of exactly what the front end lowers before code
//! generation: declarations, then each function's statements with their
//! expressions. It is the first inspectable layer above the parser — the
//! stepping stone to the MIR construction of plan M2.2, and a stable fixture
//! format for tooling and tests. Every variant of the statement tree has a
//! form here; a new variant without a form fails the build.
use super::*;

mod expression;

pub(super) fn tree_path(path: &Path) -> Result<String, String> {
    tree_path_with_imports(path, &PackageImports::new())
}

pub(super) fn tree_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut out = String::new();
    let mut printer = TreePrinter {
        out: &mut out,
        indent: 0,
        ctx: &program.ctx,
    };
    printer.program(&program);
    Ok(out)
}

// One statement's text, for consumers that print trees inside other
// structures (the CFG printer quotes block contents this way).
pub(super) fn statement_text(statement: &Statement, ctx: &CompileContext) -> String {
    let mut out = String::new();
    let mut printer = TreePrinter {
        out: &mut out,
        indent: 0,
        ctx,
    };
    printer.statement(statement);
    let mut text = out;
    while text.ends_with(char::is_whitespace) {
        text.pop();
    }
    text
}

// One expression's text, same contract. The printer composes into its own
// parameter string; the holder keeps the borrow checker satisfied.
pub(super) fn expression_text(expr: &Expr, ctx: &CompileContext) -> String {
    let mut buf = String::new();
    let mut holder = String::new();
    let mut printer = TreePrinter {
        out: &mut holder,
        indent: 0,
        ctx,
    };
    printer.expression(expr, &mut buf);
    buf
}

struct TreePrinter<'a> {
    out: &'a mut String,
    indent: usize,
    ctx: &'a CompileContext,
}

impl<'a> TreePrinter<'a> {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }
    fn nested<T>(&mut self, f: impl FnOnce(&mut TreePrinter) -> T) -> T {
        self.indent += 1;
        let value = f(self);
        self.indent -= 1;
        value
    }

    fn program(&mut self, program: &Program) {
        for (sid, def) in program.structs.iter().enumerate() {
            let fields = def
                .fields
                .iter()
                .map(|(n, t)| format!("{}: {}", n, t.name(self.ctx)))
                .collect::<Vec<_>>()
                .join(", ");
            let visibility = if def.public { "pub " } else { "" };
            self.line(&format!(
                "{}struct #{} {} {{ {} }}",
                visibility, sid, def.name, fields
            ));
        }
        for (eid, def) in program.enums.iter().enumerate() {
            let variants = def
                .variants
                .iter()
                .map(|(n, fields)| {
                    let payloads = fields
                        .iter()
                        .map(|t| t.name(self.ctx))
                        .collect::<Vec<_>>()
                        .join(", ");
                    if payloads.is_empty() {
                        n.clone()
                    } else {
                        format!("{}({})", n, payloads)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            self.line(&format!("enum #{} {} {{ {} }}", eid, def.name, variants));
        }
        for file in &program.files {
            for function in file {
                self.function(function);
            }
        }
    }

    fn function(&mut self, function: &Function) {
        let params = function
            .params
            .iter()
            .map(|(id, t)| format!("v{}: {}", id, t.name(self.ctx)))
            .collect::<Vec<_>>()
            .join(", ");
        let name = if function.is_main {
            "main"
        } else {
            &format!("#{}", function.id)
        };
        self.line(&format!(
            "fn {}({}) -> {} {{",
            name,
            params,
            function.returns.name(self.ctx)
        ));
        self.nested(|this| this.statements(&function.body));
        self.line("}");
    }

    fn statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.statement(statement);
        }
    }


    fn expressions_text(&mut self, values: &[Expr]) -> String {
        let pieces: Vec<String> = values.iter().map(|v| self.expression_text(v)).collect();
        pieces.join(", ")
    }

    fn frees_text(&self, frees: &[(usize, Type)]) -> String {
        if frees.is_empty() {
            return String::new();
        }
        let list = frees
            .iter()
            .map(|(id, t)| format!("v{}: {}", id, t.name(self.ctx)))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" (release {})", list)
    }

    fn map_place_text(&self, place: &MapPlace) -> String {
        match place {
            MapPlace::Var(id, kind) | MapPlace::VarBorrow(id, kind) => {
                format!("v{}[{}]", id, kind.label())
            }
            MapPlace::Field(id, fname, kind) | MapPlace::FieldPtr(id, fname, kind) => {
                format!("v{}.{}[{}]", id, fname, kind.label())
            }
            MapPlace::FieldPath(id, path, _, kind) => {
                format!("v{}.{}[{}]", id, path.join("."), kind.label())
            }
            MapPlace::Pointer(..) => "*map".to_owned(),
        }
    }

}

pub(super) fn operator_text(op: &Kind) -> &'static str {
    match op {
        Kind::Plus => "+",
        Kind::Minus => "-",
        Kind::Star => "*",
        Kind::Slash => "/",
        Kind::Percent => "%",
        Kind::EqEq => "==",
        Kind::NotEq => "!=",
        Kind::Less => "<",
        Kind::LessEq => "<=",
        Kind::Greater => ">",
        Kind::GreaterEq => ">=",
        Kind::And => "&&",
        Kind::Or => "||",
        _ => "?",
    }
}

fn expr_type_name(expr: &Expr) -> &'static str {
    match expr {
        Expr::Number(..) | Expr::Binary(..) => "i64",
        Expr::FloatLit(..) | Expr::ToF64(..) => "f64",
        Expr::CharLit(..) => "char",
        Expr::Unit => "()",
        Expr::BoolLit(..)
        | Expr::StrEq(..)
        | Expr::RuntimeCall(_, _, Type::Bool, ..) => "bool",
        Expr::RuntimeCall(_, _, Type::Int(IntTy::I64), ..) => "i64",
        Expr::RuntimeCall(_, _, Type::Float(FloatTy::F64), ..) => "f64",
        _ => "owned",
    }
}

/// A field path's display spelling (`a.b.cells`).
fn field_path_text(field: &[(String, Type)]) -> String {
    field
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

mod statements;
