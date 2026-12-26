    use super::*;

    const SOURCE: &str = r#"use "std/core/print.ae";

enum Shape {
    Circle(i64),
    Empty,
}

struct Point {
    x: i64,
    y: i64,
}

pub fn area(s: Shape) -> i64 {
    match s {
        Shape::Circle(r) => { return 3 * r * r; }
        Shape::Empty => { return 0; }
    }
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let v = vec[1, 2, 3];
    var total = 0;
    for i in 0..3 {
        total += v[i];
    }
    if total > 3 && p.x == 1 {
        print(to_string(total));
    } else {
        print("small");
    }
    while total > 0 {
        total -= 1;
    }
}
"#;

    const GOLDEN: &str = r#"module @ 0..551
  use "std/core/print.ae"
  decl enum Shape @ 26..68
    variant Circle @ 43..54
      payload @ 50..53
    variant Empty @ 60..65
  decl struct Point @ 70..110
    field x @ 92..95
    field y @ 104..107
  decl fn area pub @ 112..252
    param s @ 127..132
    returns @ 137..140
    body @ 141..252
      match @ 147..250
        subject
          Atom Ident "s" @ 153..154
        arm @ 165..206
          variant enum=Shape variant=Circle @ 165..181
            payload
              binding name=r @ 179..180
          body
            return @ 187..204
              Binary op=Star @ 194..203
                Binary op=Star @ 194..199
                  Atom Number 3 @ 194..195
                  Atom Ident "r" @ 198..199
                Atom Ident "r" @ 202..203
        arm @ 215..244
          variant enum=Shape variant=Empty @ 215..227
          body
            return @ 233..242
              Atom Number 0 @ 240..241
  decl fn main @ 254..550
    body @ 264..550
      binding mutable=0 name=p ty=- @ 270..299
        Struct @ 278..298
          target
            Atom Ident "Point" @ 278..283
          field x @ 286..287
            Atom Number 1 @ 289..290
          field y @ 292..293
            Atom Number 2 @ 295..296
      binding mutable=0 name=v ty=- @ 304..325
        Vector @ 312..324
          Atom Number 1 @ 316..317
          Atom Number 2 @ 319..320
          Atom Number 3 @ 322..323
      binding mutable=1 name=total ty=- @ 330..344
        Atom Number 0 @ 342..343
      for_range name=i @ 349..393
        start
          Atom Number 0 @ 358..359
        end
          Atom Number 3 @ 361..362
        body
          assign op=PlusEqual @ 373..387
            Atom Ident "total" @ 373..378
            Index @ 382..386
              base
                Atom Ident "v" @ 382..383
              index
                Atom Ident "i" @ 384..385
      if @ 398..500
        cond
          Binary op=And @ 401..422
            Binary op=Greater @ 401..410
              Atom Ident "total" @ 401..406
              Atom Number 3 @ 409..410
            Binary op=EqEq @ 414..422
              Field name=x @ 414..417
                Atom Ident "p" @ 414..415
              Atom Number 1 @ 421..422
        then
          print @ 433..457
            Call @ 439..455
              callee
                Atom Ident "to_string" @ 439..448
              arg
                Atom Ident "total" @ 449..454
        else
          print @ 479..494
            Atom Text "small" @ 485..492
      while @ 505..548
        cond
          Binary op=Greater @ 511..520
            Atom Ident "total" @ 511..516
            Atom Number 0 @ 519..520
        body
          assign op=MinusEqual @ 531..542
            Atom Ident "total" @ 531..536
            Atom Number 1 @ 540..541
"#;

    #[test]
    fn the_dump_is_the_normalized_tree_of_the_whole_file() {
        assert_eq!(ast_dump("golden.ae", SOURCE).unwrap(), GOLDEN);
    }

    #[test]
    fn the_dump_is_deterministic_and_reparses() {
        let first = ast_dump("golden.ae", SOURCE).unwrap();
        let second = ast_dump("golden.ae", SOURCE).unwrap();
        assert_eq!(first, second);
        // Repository examples render without a panic and end in a newline. The
        // sources are embedded so the test does not depend on the test's cwd.
        for (path, source) in [
            ("examples/traits.ae", include_str!("../../../../examples/traits.ae")),
            ("examples/enums.ae", include_str!("../../../../examples/enums.ae")),
        ] {
            let dump = ast_dump(path, source).unwrap_or_else(|error| panic!("{path}: {error}"));
            assert!(dump.starts_with("module @ 0.."), "{path}");
            assert!(dump.ends_with('\n'), "{path}");
        }
    }

    #[test]
    fn a_parse_error_renders_one_positioned_line() {
        let error = ast_dump("broken.ae", "fn main() {\n    let = 3;\n}\n").unwrap_err();
        assert!(error.starts_with("error @ "), "{error}");
        assert!(error.ends_with(": expected identifier"), "{error}");
    }

    #[test]
    fn an_expression_dump_mirrors_the_statement_view() {
        let dump = expression_dump("expression.ae", "a + b * 2").unwrap();
        assert_eq!(
            dump,
            "Binary op=Plus @ 0..9\n  Atom Ident \"a\" @ 0..1\n  Binary op=Star @ 4..9\n    Atom Ident \"b\" @ 4..5\n    Atom Number 2 @ 8..9\n"
        );
    }
