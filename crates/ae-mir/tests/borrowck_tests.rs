use ae_mir::{
    BasicBlockData, BasicBlockId, Body, BorrowErrorKind, BorrowKind, ConstValue, Constant, LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue,
    Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, check_body,
};
use ae_ty::{IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn assign(place: Place, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(place, rvalue))
}

fn field_place(local: LocalId, field: usize) -> Place {
    Place::from_local(local).project(ProjectionElem::Field(field))
}

fn index_place(local: LocalId, idx_local: LocalId) -> Place {
    Place::from_local(local).project(ProjectionElem::Index(idx_local))
}

#[test]
fn partial_move_allows_disjoint_field_read() {
    // _0: String, _1: Struct(0) (arg with 2 non-Copy fields), _2: String
    let mut body = Body::new("partial_move_ok", 1);
    body.locals = vec![
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(Operand::Move(field_place(LocalId(1), 0))),
            ),
            assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Move(field_place(LocalId(1), 1))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    assert_eq!(check_body(&body), Ok(()));
}

#[test]
fn moved_field_read_is_rejected() {
    let mut body = Body::new("moved_field_err", 1);
    body.locals = vec![
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(Operand::Move(field_place(LocalId(1), 0))),
            ),
            assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Copy(field_place(LocalId(1), 0))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let errs = check_body(&body).expect_err("expected use-after-move error");
    assert!(
        errs.iter().any(|e| matches!(
            &e.kind,
            BorrowErrorKind::UseOfMoved { place } if *place == field_place(LocalId(1), 0)
        )),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn whole_struct_read_after_partial_move_is_rejected() {
    let mut body = Body::new("whole_after_partial_move_err", 1);
    body.locals = vec![
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(Operand::Move(field_place(LocalId(1), 0))),
            ),
            assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Move(Place::from_local(LocalId(1)))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let errs = check_body(&body).expect_err("expected use of partially moved struct");
    assert!(
        errs.iter().any(|e| matches!(
            &e.kind,
            BorrowErrorKind::PartialMove { place } if *place == Place::from_local(LocalId(1))
        )),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn reinitializing_moved_field_restores_whole_struct() {
    let mut body = Body::new("reinit_field_ok", 2);
    body.locals = vec![
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                Place::from_local(LocalId(3)),
                Rvalue::Use(Operand::Move(field_place(LocalId(1), 0))),
            ),
            assign(
                field_place(LocalId(1), 0),
                Rvalue::Use(Operand::Move(Place::from_local(LocalId(2)))),
            ),
            assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Move(Place::from_local(LocalId(1)))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    assert_eq!(check_body(&body), Ok(()));
}

#[test]
fn uninitialized_local_read_is_rejected() {
    let mut body = Body::new("uninit_err", 0);
    body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Var),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            Place::from_local(LocalId(0)),
            Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1)))),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let errs = check_body(&body).expect_err("expected uninitialized local error");
    assert!(
        errs.iter().any(|e| matches!(
            &e.kind,
            BorrowErrorKind::UseOfUninitialized { place } if *place == Place::from_local(LocalId(1))
        )),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn branch_merge_use_after_move_on_one_branch_is_rejected() {
    // bb0: switch(_1) -> bb1 | bb2
    // bb1: _3 = move _2; goto bb3
    // bb2: goto bb3
    // bb3: _0 = move _2; return
    let mut body = Body::new("branch_merge_move_err", 2);
    body.locals = vec![
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Bool, Mutability::Not, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(1))),
                targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                Place::from_local(LocalId(3)),
                Rvalue::Use(Operand::Move(Place::from_local(LocalId(2)))),
            )],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(3),
            })),
        ),
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(3),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Move(Place::from_local(LocalId(2)))),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let errs = check_body(&body).expect_err("expected merge-point maybe-uninit error");
    assert!(
        errs.iter().any(|e| matches!(
            &e.kind,
            BorrowErrorKind::UseOfMaybeUninitialized { place } if *place == Place::from_local(LocalId(2))
        )),
        "unexpected errors: {errs:?}"
    );
}

#[path = "borrowck_tests/control_flow.rs"]
mod control_flow;
