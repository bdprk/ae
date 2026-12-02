use crate::frontend::*;
use crate::frontend::cfg::{CfgBlock, CfgFunction, CfgTerminator};
use super::MutSigs;
use super::regions::{BorrowRegions, NllRegions, ScopeRegions};

    fn function_of(blocks: Vec<CfgBlock>) -> CfgFunction {
        CfgFunction { id: 0, is_main: true, params: Vec::new(), returns: Type::Int(IntTy::I64), blocks }
    }

    fn block(id: usize, statements: Vec<Statement>, terminator: CfgTerminator) -> CfgBlock {
        CfgBlock { id, statements, terminator }
    }

    // A one-block function: the view is declared, the base is written while
    // the view is still readable, and the view is read afterwards.
    #[test]
    fn a_write_inside_a_view_lifetime_is_a_conflict() {
        // let v = slice_view(s, 0, 3);
        // s = "other";        <- conflict
        // print(v);
        let statements = vec![
            Statement::Declare(10, Expr::SliceView(5, None, Box::new(Expr::Number(0)), Box::new(Expr::Number(3)), 1, 1)),
            Statement::Assign(5, Expr::StrLit("other".to_owned(), 2, 8), true),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 3, 6))),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let regions = NllRegions::compute(&function, &[(10, 5, None)]);
        assert!(regions.live_in[&0].contains(&10), "the view is live on entry: {:?}", regions.live_in);
        let error = BorrowRegions::run(&function, &MutSigs::new(), &CompileContext::new()).unwrap_err();
        assert!(error.contains("may still be read"), "the NLL check fires: {error}");
    }

    // The same shape with the write after the view's last use: the region
    // dies at the read, so the write is outside it (L1's allowance).
    #[test]
    fn a_write_after_the_last_view_use_is_outside_the_region() {
        // let v = slice_view(s, 0, 3);
        // print(v);
        // s = "other";        <- allowed once enforcement moves onto the graph
        let statements = vec![
            Statement::Declare(10, Expr::SliceView(5, None, Box::new(Expr::Number(0)), Box::new(Expr::Number(3)), 1, 1)),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 2, 6))),
            Statement::Assign(5, Expr::StrLit("other".to_owned(), 3, 8), true),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let regions = NllRegions::compute(&function, &[(10, 5, None)]);
        // The view's last read is the print, inside this block, so the
        // entry liveness still includes it — but nothing reads the view
        // after the write, which is what the check asks.
        assert!(regions.live_in[&0].contains(&10), "the view is live on entry: {:?}", regions.live_in);
        assert!(BorrowRegions::run(&function, &MutSigs::new(), &CompileContext::new()).is_ok(), "no conflict after the last use");
    }

    // Scope regions keep their union meet: a for's container is borrowed for
    // the whole loop, on every path, whatever the view rules say.
    #[test]
    fn a_loop_container_stays_borrowed_across_its_scope() {
        // for t in cur { push(words, 1); }  <- words is the loop's container
        let statements = vec![
            Statement::For(20, 9, Vec::new(), 2, 1, 1),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let regions = ScopeRegions::compute(&function);
        assert!(regions.live_in[0].contains(&9), "the container is live on entry: {:?}", regions.live_in);
    }

    // The mut lending call faces (M2.5): signature #7's parameter 0 is
    // `&mut Struct`, the receiver slot is 5, and view 10 hangs off slot 5.
    fn mut_call() -> Expr {
        Expr::Call(7, vec![Argument::Borrow(5, true)], Type::Int(IntTy::I64))
    }

    fn mut_sigs() -> MutSigs {
        HashMap::from([(7usize, vec![0usize])])
    }

    fn view_declaration() -> Statement {
        Statement::Declare(10, Expr::SliceView(5, None, Box::new(Expr::Number(0)), Box::new(Expr::Number(3)), 1, 1))
    }

    // A mut call while the view may still be read later: the callee may
    // write any field of the borrowed struct, so the call releases the
    // viewed bytes — the same whole-variable rule a write takes.
    #[test]
    fn a_mut_call_inside_a_view_lifetime_is_a_conflict() {
        // let v = slice_view(s, 0, 3);
        // let r = s.mutate();   <- conflict: the callee may write any field
        // print(v);
        let statements = vec![
            view_declaration(),
            Statement::Assign(9, mut_call(), false),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 3, 6))),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let error = BorrowRegions::run(&function, &mut_sigs(), &CompileContext::new()).unwrap_err();
        assert!(error.contains("may still be read"), "the release fires: {error}");
    }

    // The same call after the view's last use is outside the region — the
    // M2.5 relaxation this slice brings to mut receivers.
    #[test]
    fn a_mut_call_after_the_last_view_use_is_outside_the_region() {
        // let v = slice_view(s, 0, 3);
        // print(v);
        // let r = s.mutate();   <- allowed: nothing reads the view later
        let statements = vec![
            view_declaration(),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 2, 6))),
            Statement::Assign(9, mut_call(), false),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        assert!(BorrowRegions::run(&function, &mut_sigs(), &CompileContext::new()).is_ok(), "no conflict after the last use");
    }

    // The ordered face: the language pins left-to-right evaluation, so a
    // view read AFTER the mut call in the same statement reads released
    // bytes — the ordered walk rejects it even though the statement-level
    // suffix rule cannot see intra-statement order.
    #[test]
    fn a_view_read_after_a_mut_call_in_one_statement_is_a_conflict() {
        // let r = s.mutate() + len(v);   <- the read follows the release
        let statements = vec![
            view_declaration(),
            Statement::Assign(9, Expr::Binary(
                Box::new(mut_call()),
                Kind::Plus,
                Box::new(Expr::Variable(10, Type::StrView, 2, 8)),
                2, 4, Type::Int(IntTy::I64),
            ), false),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let error = BorrowRegions::run(&function, &mut_sigs(), &CompileContext::new()).unwrap_err();
        assert!(error.contains("after a mut call"), "the ordered walk fires: {error}");
    }

    // The mirror: the read precedes the call, so it sees the bytes intact —
    // allowed, the exact allowance the ordered walk exists to keep.
    #[test]
    fn a_view_read_before_a_mut_call_in_one_statement_is_allowed() {
        // let r = len(v) + s.mutate();   <- the read precedes the release
        let statements = vec![
            view_declaration(),
            Statement::Assign(9, Expr::Binary(
                Box::new(Expr::Variable(10, Type::StrView, 2, 8)),
                Kind::Plus,
                Box::new(mut_call()),
                2, 4, Type::Int(IntTy::I64),
            ), false),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        assert!(BorrowRegions::run(&function, &mut_sigs(), &CompileContext::new()).is_ok(), "the read saw the bytes intact");
    }

    // A mut call in a branch condition releases at the block's end: the arm
    // that reads the view afterwards is the conflict the terminator scan
    // exists to catch — the statements-only scan would miss it.
    #[test]
    fn a_mut_call_in_a_branch_condition_releasing_to_a_reading_arm_is_a_conflict() {
        // let v = slice_view(s, 0, 3);
        // if s.mutate() == 1 { print(v); } else { }
        let statements = vec![view_declaration()];
        let then_block = block(1, vec![
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 3, 6))),
        ], CfgTerminator::Return(Expr::Number(0)));
        let else_block = block(2, Vec::new(), CfgTerminator::Return(Expr::Number(0)));
        let entry = block(0, statements, CfgTerminator::Branch(mut_call(), 1, 2));
        let function = function_of(vec![entry, then_block, else_block]);
        let error = BorrowRegions::run(&function, &mut_sigs(), &CompileContext::new()).unwrap_err();
        assert!(error.contains("terminator mut call"), "the terminator scan fires: {error}");
    }

    // The mut position matters: signature #7's parameter 1 is the mutable
    // one, so a borrow at position 0 (a plain read-only lend) releases
    // nothing — even though the same borrow at position 1 would.
    #[test]
    fn a_borrow_at_a_read_only_position_releases_nothing() {
        let call = Expr::Call(7, vec![Argument::Borrow(5, true), Argument::Value(Expr::Number(1))], Type::Int(IntTy::I64));
        let statements = vec![
            view_declaration(),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 2, 6))),
            Statement::Assign(9, call, false),
            Statement::Print(Printed::Expr(Expr::Variable(10, Type::StrView, 4, 8))),
        ];
        let function = function_of(vec![block(0, statements, CfgTerminator::Unreachable)]);
        let sigs: MutSigs = HashMap::from([(7usize, vec![1usize])]);
        assert!(BorrowRegions::run(&function, &sigs, &CompileContext::new()).is_ok(), "position 0 is not the mutable one");
    }
