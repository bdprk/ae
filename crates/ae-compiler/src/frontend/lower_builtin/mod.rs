//! Resolved-route builtin call lowering.
mod collections;
mod concurrency;
mod io;

use super::*;
use super::route_marks::resolved_builtin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeIntrinsic {
    SharedNew,
    SharedGet,
    MutexNew,
    MutexLock,
    ChanNew,
    ChanSend,
    ChanTrySend,
    ChanRecv,
    ChanSelect,
    ExecNew,
    ExecRun,
    ScopeNew,
    PoolNew,
    PoolJoin,
}

impl RuntimeIntrinsic {
    /// Returns the AE source-level builtin name for this intrinsic.
    pub const fn name(self) -> &'static str {
        match self {
            Self::SharedNew => "shared_new",
            Self::SharedGet => "shared_get",
            Self::MutexNew => "mutex_new",
            Self::MutexLock => "mutex_lock",
            Self::ChanNew => "chan_new",
            Self::ChanSend => "chan_send",
            Self::ChanTrySend => "chan_try_send",
            Self::ChanRecv => "chan_recv",
            Self::ChanSelect => "chan_select",
            Self::ExecNew => "exec_new",
            Self::ExecRun => "exec_run",
            Self::ScopeNew => "scope_new",
            Self::PoolNew => "pool_new",
            Self::PoolJoin => "pool_join",
        }
    }

    /// Returns the allowlist family (`sync`, `chan`, or `task`) for this intrinsic.
    pub const fn family(self) -> &'static str {
        match self {
            Self::SharedNew | Self::SharedGet | Self::MutexNew | Self::MutexLock => "sync",
            Self::ChanNew | Self::ChanSend | Self::ChanTrySend | Self::ChanRecv | Self::ChanSelect => "chan",
            Self::ExecNew | Self::ExecRun | Self::ScopeNew | Self::PoolNew | Self::PoolJoin => "task",
        }
    }
}

/// The runtime-object intrinsic surface frozen by ADR-0224. Keep this list
/// in sync with `docs/architecture/intrinsic-allowlist.txt`;
/// `tests/intrinsic_freeze.rs` inspects this registry directly.
pub const RUNTIME_OBJECT_INTRINSICS: &[RuntimeIntrinsic] = &[
    RuntimeIntrinsic::SharedNew,
    RuntimeIntrinsic::SharedGet,
    RuntimeIntrinsic::MutexNew,
    RuntimeIntrinsic::MutexLock,
    RuntimeIntrinsic::ChanNew,
    RuntimeIntrinsic::ChanSend,
    RuntimeIntrinsic::ChanTrySend,
    RuntimeIntrinsic::ChanRecv,
    RuntimeIntrinsic::ChanSelect,
    RuntimeIntrinsic::ExecNew,
    RuntimeIntrinsic::ExecRun,
    RuntimeIntrinsic::ScopeNew,
    RuntimeIntrinsic::PoolNew,
    RuntimeIntrinsic::PoolJoin,
];

impl<'a> Parser<'a> {
    /// The pure value builtins, lowered with the same `Expr` variants and the
    /// same argument rules the typed route applies (positions included). The
    /// resolved Call arm dispatches here for `resolved_builtin` names; no
    /// `Argument::Borrow` machinery is involved because every one of these
    /// builtins only reads its arguments.
    pub(super) fn lower_resolved_builtin(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        callee: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        debug_assert!(RUNTIME_OBJECT_INTRINSICS.iter().all(|intrinsic| resolved_builtin(intrinsic.name())));
        self.seek_scalar_offset(callee.range.start);
        let (line, column) = self.position();
        if let Some(res) = self.try_lower_builtin_collection(name, expression, arguments, slots, line, column)? {
            return Ok(res);
        }
        if let Some(res) = self.try_lower_builtin_concurrency(name, expression, arguments, slots, line, column)? {
            return Ok(res);
        }
        if let Some(res) = self.try_lower_builtin_io(name, expression, arguments, slots, line, column)? {
            return Ok(res);
        }
        self.lower_resolved_builtin_surface(name, expression, callee, arguments, slots)
    }

    pub(super) fn expect_resolved_builtin_arity(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        expected: usize,
    ) -> Result<(), ae_span::Diagnostic> {
        if arguments.len() < expected {
            self.seek_scalar_offset(expression.range.end);
            self.cursor.pos = self.cursor.pos.saturating_sub(1);
            return Err(self.fail("expected expression").with_code("E0011"));
        }
        if arguments.len() > expected {
            self.seek_scalar_offset(arguments[expected].range.start);
            self.cursor.pos = self.cursor.pos.saturating_sub(1);
            self.take(Kind::RParen)?;
        }
        Ok(())
    }

}
