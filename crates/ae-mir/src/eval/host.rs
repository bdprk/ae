//! Host adapter for MIR evaluation: I/O, process, and builtin dispatch.

use std::cell::RefCell;
use std::rc::Rc;

use ae_ty::TyKind;

use crate::ir::{BasicBlockId, Body, Place};

use super::{MapKey, MirEvalError, MirValue};

mod ext;
mod fs;
mod json;
mod map;
mod math;
mod net;
mod ops;
mod proc;
mod sync;
mod tasks;

/// Context for one host/intrinsic call.
pub struct HostCall<'a> {
    pub body: &'a Body,
    pub block: BasicBlockId,
    pub name: &'a str,
    pub args: Vec<MirValue>,
    pub destination: &'a Place,
}

/// Host services used by [`super::eval_module_with_host`].
pub trait HostAdapter {
    fn call(&mut self, call: HostCall<'_>) -> Result<MirValue, MirEvalError>;

    /// Clone a host that can run on a spawned thread, sharing process state.
    fn clone_threaded(&self) -> Option<Box<dyn HostAdapter + Send>> {
        None
    }

    /// Stores a C callback registered by `ae_callback_register`.
    fn store_callback(&mut self, _value: Option<MirValue>) {}

    /// Loads the currently registered C callback, if any.
    fn load_callback(&self) -> Option<MirValue> {
        None
    }

    fn exec_new(&mut self) -> i64 {
        1
    }

    fn task_push(&mut self, _ex: i64, _callable: MirValue, _captures: Vec<MirValue>) {}

    fn task_take_all(&mut self, _ex: i64) -> Vec<(MirValue, Vec<MirValue>)> {
        Vec::new()
    }

    fn task_yield(&mut self) {}

    fn bind_task(&mut self, _node: std::sync::Arc<tasks::TaskNode>) {}

    fn unbind_task(&mut self) {}
}

/// Default host: every intrinsic is an unknown function.
pub struct RejectHost;

impl HostAdapter for RejectHost {
    fn call(&mut self, call: HostCall<'_>) -> Result<MirValue, MirEvalError> {
        Err(MirEvalError::UnknownFunction {
            block: call.block,
            name: call.name.to_string(),
        })
    }
}

/// Shared process state for [`BuiltinHost`].
pub(crate) struct HostInner {
    pub stdout: String,
    pub stderr: String,
    pub args: Vec<String>,
    pub exit_code: Option<u8>,
    pub atomics: Vec<i64>,
    pub shared: Vec<super::send::SendValue>,
    pub chans: Vec<std::sync::Arc<sync::Chan>>,
    pub mutexes: Vec<std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    pub file_locks: Vec<sync::FileLockSlot>,
    pub net: Vec<Option<net::NetHandle>>,
    pub procs: Vec<Option<proc::ProcSlot>>,
    pub callback: Option<super::send::SendValue>,
    pub execs: Vec<Vec<(super::send::SendValue, Vec<super::send::SendValue>)>>,
    pub tasks: tasks::TaskTable,
}

/// In-process host that captures stdout and implements core builtins.
#[derive(Clone)]
pub struct BuiltinHost {
    pub(crate) inner: std::sync::Arc<std::sync::Mutex<HostInner>>,
}

impl BuiltinHost {
    pub fn new(args: Vec<String>) -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(HostInner {
                stdout: String::new(),
                stderr: String::new(),
                args,
                exit_code: None,
                atomics: Vec::new(),
                shared: Vec::new(),
                chans: Vec::new(),
                mutexes: Vec::new(),
                file_locks: Vec::new(),
                net: Vec::new(),
                procs: Vec::new(),
                callback: None,
                execs: Vec::new(),
                tasks: tasks::TaskTable::new(),
            })),
        }
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, HostInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Captured standard output after interpretation.
    pub fn stdout_text(&self) -> String {
        self.lock().stdout.clone()
    }

    /// Exit code recorded by `exit`, if any.
    pub fn exit_code(&self) -> Option<u8> {
        self.lock().exit_code
    }

    pub(crate) fn store_callback(&mut self, value: Option<MirValue>) {
        self.lock().callback = value.map(|v| v.to_send());
    }

    pub(crate) fn load_callback(&self) -> Option<MirValue> {
        self.lock()
            .callback
            .clone()
            .map(MirValue::from_send)
    }

    pub(crate) fn attach_task(&self, node: std::sync::Arc<tasks::TaskNode>) {
        self.lock()
            .tasks
            .current
            .insert(std::thread::current().id(), node);
    }

    pub(crate) fn detach_task(&self) {
        self.lock().tasks.current.remove(&std::thread::current().id());
    }

    pub(crate) fn task_yield_now(&self) {
        let node = {
            let inner = self.lock();
            inner
                .tasks
                .current
                .get(&std::thread::current().id())
                .cloned()
        };
        if let Some(node) = node {
            node.set(tasks::Turn::Yielded);
            node.wait_until(&[tasks::Turn::Run, tasks::Turn::Done]);
        }
    }
}

pub(crate) fn new_task_node() -> std::sync::Arc<tasks::TaskNode> {
    std::sync::Arc::new(tasks::TaskNode::new())
}

pub(crate) use tasks::Turn;


impl Default for BuiltinHost {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl HostAdapter for BuiltinHost {
    fn call(&mut self, call: HostCall<'_>) -> Result<MirValue, MirEvalError> {
        ops::dispatch(self, call)
    }

    fn clone_threaded(&self) -> Option<Box<dyn HostAdapter + Send>> {
        Some(Box::new(self.clone()))
    }

    fn store_callback(&mut self, value: Option<MirValue>) {
        BuiltinHost::store_callback(self, value);
    }

    fn load_callback(&self) -> Option<MirValue> {
        BuiltinHost::load_callback(self)
    }

    fn exec_new(&mut self) -> i64 {
        let mut inner = self.lock();
        inner.execs.push(Vec::new());
        inner.execs.len() as i64
    }

    fn task_push(&mut self, ex: i64, callable: MirValue, captures: Vec<MirValue>) {
        if ex < 1 {
            return;
        }
        let mut inner = self.lock();
        if let Some(queue) = inner.execs.get_mut(ex as usize - 1) {
            queue.push((
                callable.to_send(),
                captures.iter().map(MirValue::to_send).collect(),
            ));
        }
    }

    fn task_take_all(&mut self, ex: i64) -> Vec<(MirValue, Vec<MirValue>)> {
        if ex < 1 {
            return Vec::new();
        }
        let mut inner = self.lock();
        inner
            .execs
            .get_mut(ex as usize - 1)
            .map(|queue| {
                queue
                    .drain(..)
                    .map(|(callable, captures)| {
                        (
                            MirValue::from_send(callable),
                            captures.into_iter().map(MirValue::from_send).collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn task_yield(&mut self) {
        self.task_yield_now();
    }

    fn bind_task(&mut self, node: std::sync::Arc<tasks::TaskNode>) {
        self.attach_task(node);
    }

    fn unbind_task(&mut self) {
        self.detach_task();
    }
}

pub(super) fn dest_ty(body: &Body, dest: &Place) -> Option<TyKind> {
    body.locals.get(dest.local.index()).map(|decl| decl.ty)
}

pub(super) fn wrap_result(
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    ok: bool,
    payload: MirValue,
) -> Result<MirValue, MirEvalError> {
    match dest_ty(body, dest) {
        Some(TyKind::Enum(_, eid)) => {
            let layouts = body.meta.enum_layouts.get(&eid).ok_or_else(|| {
                MirEvalError::UnsupportedFeature {
                    block,
                    detail: format!("enum layout {eid} missing for host result"),
                }
            })?;
            let variant = if ok {
                match &payload {
                    MirValue::Unit => layouts
                        .iter()
                        .position(|fields| fields.is_empty())
                        .unwrap_or(0),
                    MirValue::String(_) => layouts
                        .iter()
                        .position(|fields| fields.as_slice() == [TyKind::String])
                        .unwrap_or(0),
                    MirValue::Int(_, _) => layouts
                        .iter()
                        .position(|fields| matches!(fields.as_slice(), [TyKind::Int(_)]))
                        .unwrap_or(0),
                    MirValue::Float(_, _) => layouts
                        .iter()
                        .position(|fields| matches!(fields.as_slice(), [TyKind::Float(_)]))
                        .unwrap_or(0),
                    MirValue::Bool(_) => layouts
                        .iter()
                        .position(|fields| fields.as_slice() == [TyKind::Bool])
                        .unwrap_or(0),
                    MirValue::Vector(_) => layouts
                        .iter()
                        .position(|fields| matches!(fields.as_slice(), [TyKind::Vector(_)]))
                        .unwrap_or(0),
                    MirValue::Aggregate { .. } => layouts
                        .iter()
                        .position(|fields| matches!(fields.as_slice(), [TyKind::Struct(_)]))
                        .unwrap_or(0),
                    _ => 0,
                }
            } else {
                layouts
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, fields)| fields.as_slice() == [TyKind::String])
                    .map(|(index, _)| index)
                    .or_else(|| layouts.iter().position(|fields| fields.is_empty()))
                    .unwrap_or(1)
            };
            let fields = if layouts.get(variant).is_some_and(|f| f.is_empty()) {
                Vec::new()
            } else {
                vec![payload]
            };
            Ok(MirValue::Enum {
                def_id: eid,
                variant,
                fields,
            })
        }
        Some(TyKind::String) if ok => Ok(payload),
        Some(TyKind::String) => Err(MirEvalError::AssertionFailed {
            block,
            message: match payload {
                MirValue::String(s) => s,
                other => format!("{other:?}"),
            },
        }),
        _ if ok => Ok(payload),
        _ => Err(MirEvalError::AssertionFailed {
            block,
            message: match payload {
                MirValue::String(s) => s,
                other => format!("{other:?}"),
            },
        }),
    }
}

pub(super) fn need<'a>(
    block: BasicBlockId,
    args: &'a [MirValue],
    idx: usize,
    name: &str,
) -> Result<&'a MirValue, MirEvalError> {
    args.get(idx).ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: format!("{name} missing argument {idx}"),
    })
}

pub(super) fn as_str(block: BasicBlockId, value: &MirValue) -> Result<String, MirEvalError> {
    match value.peel() {
        MirValue::String(s) => Ok(s),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected string, found {other:?}"),
        }),
    }
}

pub(super) fn as_int(block: BasicBlockId, value: &MirValue) -> Result<i128, MirEvalError> {
    match value.peel() {
        MirValue::Int(v, _) => Ok(v),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected integer, found {other:?}"),
        }),
    }
}

pub(super) fn as_vector(
    block: BasicBlockId,
    value: &MirValue,
) -> Result<std::rc::Rc<std::cell::RefCell<Vec<MirValue>>>, MirEvalError> {
    match value.peel() {
        MirValue::Vector(v) => Ok(v),
        MirValue::Slice { buf, start, len } => Ok(std::rc::Rc::new(std::cell::RefCell::new(
            buf.borrow()
                .get(start..start.saturating_add(len))
                .unwrap_or(&[])
                .to_vec(),
        ))),
        MirValue::Array(elems) => Ok(std::rc::Rc::new(std::cell::RefCell::new(elems))),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected vector, found {other:?}"),
        }),
    }
}

pub(super) struct SeqRef {
    pub buf: std::rc::Rc<std::cell::RefCell<Vec<MirValue>>>,
    pub start: usize,
    pub len: usize,
}

pub(super) fn as_seq(block: BasicBlockId, value: &MirValue) -> Result<SeqRef, MirEvalError> {
    match value.peel() {
        MirValue::Vector(buf) => {
            let len = buf.borrow().len();
            Ok(SeqRef {
                buf,
                start: 0,
                len,
            })
        }
        MirValue::Slice { buf, start, len } => Ok(SeqRef { buf, start, len }),
        MirValue::Array(elems) => {
            let len = elems.len();
            Ok(SeqRef {
                buf: std::rc::Rc::new(std::cell::RefCell::new(elems)),
                start: 0,
                len,
            })
        }
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected vector, found {other:?}"),
        }),
    }
}

type MapStore = Rc<RefCell<Vec<(MapKey, MirValue)>>>;

pub(super) fn as_map(
    block: BasicBlockId,
    value: &MirValue,
) -> Result<MapStore, MirEvalError> {
    match value.peel() {
        MirValue::Map(m) => Ok(m),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected map, found {other:?}"),
        }),
    }
}
