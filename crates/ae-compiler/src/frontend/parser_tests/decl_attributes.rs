use super::*;

fn parse_program(source: &str) -> (Vec<Function>, Vec<StructDef>, Vec<TraitDef>) {
    let tokens = Rc::new(ae_syntax::lex_diagnostic(source).expect("lex source"));
    let mut functions = SharedFunctions::default();
    let mut structs = Vec::new();
    let mut struct_names = HashMap::new();
    let mut enums = Vec::new();
    let mut enum_names = HashMap::new();
    let mut generics = Generics::default();
    let mut ctx = CompileContext::new();
    let mut next_id = 0;

    let mut parser = make_parser(
        "attr_decl.ae",
        source,
        Rc::clone(&tokens),
        &mut functions,
        &mut structs,
        &mut struct_names,
        &mut enums,
        &mut enum_names,
        &mut generics,
        &mut ctx,
    );
    let declarations = parser
        .collect_functions(&mut next_id, 0)
        .expect("pass 1 collect_functions");

    parser.cursor.pos = 0;
    let lowered = parser
        .program(&declarations)
        .expect("pass 2 program");
    let traits = std::mem::take(&mut parser.tables.generics.traits);
    drop(parser);
    (lowered, structs, traits)
}

#[test]
fn leading_attributes_before_pub_fn_struct_and_trait() {
    let source = r#"
#[stable]
pub trait Greeter {
    fn greet(&self) -> i64;
}

#[stable]
#[derive(Copy)]
pub struct Point {
    x: i64,
    y: i64,
}

#[stable]
pub fn add_one(x: i64) -> i64 {
    return x + 1;
}

fn main() {
    let p = Point { x: 1, y: 2 };
    print(add_one(p.x + p.y));
}
"#;

    let (funcs, structs, traits) = parse_program(source);
    assert!(traits.iter().any(|t| t.name == "Greeter"));
    assert_eq!(structs.len(), 1);
    assert_eq!(structs[0].name, "Point");
    assert!(structs[0].public);
    assert!(structs[0].is_copy);
    assert_eq!(funcs.len(), 2);
}
