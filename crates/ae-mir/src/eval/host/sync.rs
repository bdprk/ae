//! Atomic, shared, mutex, channel and file-lock builtins for the MIR host.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use super::{as_int, as_str, need};
use crate::eval::send::SendValue;
use crate::eval::{MirEvalError, MirValue};
use crate::ir::BasicBlockId;

pub(crate) struct Chan {
    cap: i64,
    state: Mutex<ChanState>,
    cv: Condvar,
}

struct ChanState {
    buf: VecDeque<SendValue>,
    closed: bool,
}

pub(crate) struct FileLockSlot {
    path: String,
    exclusive: bool,
    shared: i64,
}

impl Chan {
    fn new(cap: i64) -> Self {
        Self {
            cap,
            state: Mutex::new(ChanState {
                buf: VecDeque::new(),
                closed: false,
            }),
            cv: Condvar::new(),
        }
    }
}

pub(super) fn dispatch(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<Option<MirValue>, MirEvalError> {
    Ok(Some(match name {
        "atomic_new" => {
            let mut inner = host.lock();
            inner.atomics.push(as_int(block, need(block, args, 0, name)?)? as i64);
            MirValue::i64(inner.atomics.len() as i64)
        }
        "atomic_load" => {
            let inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.atomics.len())?;
            MirValue::i64(inner.atomics[id])
        }
        "atomic_store" => {
            let mut inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.atomics.len())?;
            inner.atomics[id] = as_int(block, need(block, args, 1, name)?)? as i64;
            MirValue::Unit
        }
        "atomic_add" => {
            let mut inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.atomics.len())?;
            let delta = as_int(block, need(block, args, 1, name)?)? as i64;
            let old = inner.atomics[id];
            inner.atomics[id] = old.wrapping_add(delta);
            MirValue::i64(old)
        }
        "atomic_cas" => {
            let mut inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.atomics.len())?;
            let expect = as_int(block, need(block, args, 1, name)?)? as i64;
            let next = as_int(block, need(block, args, 2, name)?)? as i64;
            if inner.atomics[id] == expect {
                inner.atomics[id] = next;
                MirValue::Bool(true)
            } else {
                MirValue::Bool(false)
            }
        }
        "shared_new" => {
            let mut inner = host.lock();
            inner.shared.push(need(block, args, 0, name)?.to_send());
            MirValue::i64(inner.shared.len() as i64)
        }
        "shared_get" => {
            let inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.shared.len())?;
            MirValue::from_send(inner.shared[id].clone())
        }
        "shared_set" => {
            let mut inner = host.lock();
            let id = handle(block, need(block, args, 0, name)?, inner.shared.len())?;
            inner.shared[id] = need(block, args, 1, name)?.to_send();
            MirValue::Unit
        }
        "mutex_new" => {
            let mut inner = host.lock();
            inner
                .mutexes
                .push(Arc::new((Mutex::new(false), Condvar::new())));
            MirValue::i64(inner.mutexes.len() as i64)
        }
        "mutex_lock" => {
            let mutex = {
                let inner = host.lock();
                let id = handle(block, need(block, args, 0, name)?, inner.mutexes.len())?;
                (id as i64 + 1, Arc::clone(&inner.mutexes[id]))
            };
            let (lock, cv) = &*mutex.1;
            let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
            while *held {
                held = cv.wait(held).unwrap_or_else(|e| e.into_inner());
            }
            *held = true;
            MirValue::i64(mutex.0)
        }
        "mutex_unlock" => {
            unlock_mutex(host, block, need(block, args, 0, name)?)?;
            MirValue::Unit
        }
        "chan_new" => {
            let cap = as_int(block, need(block, args, 0, name)?)? as i64;
            if cap < 0 {
                return Err(MirEvalError::AssertionFailed {
                    block,
                    message: "chan_new capacity must be non-negative".to_string(),
                });
            }
            let mut inner = host.lock();
            inner.chans.push(Arc::new(Chan::new(cap)));
            MirValue::i64(inner.chans.len() as i64)
        }
        "chan_send" => MirValue::Bool(chan_send(host, block, args, true)?),
        "chan_try_send" => MirValue::Bool(chan_send(host, block, args, false)?),
        "chan_recv" => chan_recv(host, block, args)?,
        "chan_close" => {
            let chan = chan_of(host, block, need(block, args, 0, name)?)?;
            let mut state = chan.state.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            chan.cv.notify_all();
            MirValue::Unit
        }
        "chan_select" => chan_select(host, block, args)?,
        "lock_file" => lock_file(host, block, args)?,
        "unlock_file" => unlock_file(host, block, args)?,
        "task_yield" => {
            host.task_yield_now();
            MirValue::Unit
        }
        "exec_new" | "scope_new" => {
            let mut inner = host.lock();
            inner.execs.push(Vec::new());
            MirValue::i64(inner.execs.len() as i64)
        }
        "pool_new" => {
            let _ = as_int(block, need(block, args, 0, name)?)?;
            let mut inner = host.lock();
            inner.execs.push(Vec::new());
            MirValue::i64(inner.execs.len() as i64)
        }
        _ => return Ok(None),
    }))
}

pub(super) fn unlock_mutex(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<(), MirEvalError> {
    let mutex = {
        let inner = host.lock();
        let id = handle(block, value, inner.mutexes.len())?;
        Arc::clone(&inner.mutexes[id])
    };
    let (lock, cv) = &*mutex;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    *held = false;
    cv.notify_one();
    Ok(())
}

fn chan_of(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<Arc<Chan>, MirEvalError> {
    let inner = host.lock();
    let id = handle(block, value, inner.chans.len())?;
    Ok(Arc::clone(&inner.chans[id]))
}

fn chan_send(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
    wait: bool,
) -> Result<bool, MirEvalError> {
    let chan = chan_of(host, block, need(block, args, 0, "chan_send")?)?;
    let value = need(block, args, 1, "chan_send")?.to_send();
    let mut state = chan.state.lock().unwrap_or_else(|e| e.into_inner());
    if !wait {
        if state.closed || chan.cap <= 0 || state.buf.len() as i64 >= chan.cap {
            return Ok(false);
        }
        state.buf.push_back(value);
        chan.cv.notify_all();
        return Ok(true);
    }
    if chan.cap == 0 {
        while !state.closed && !state.buf.is_empty() {
            state = chan.cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if state.closed {
            return Ok(false);
        }
        state.buf.push_back(value);
        chan.cv.notify_all();
        while !state.closed && !state.buf.is_empty() {
            state = chan.cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        return Ok(!state.closed || state.buf.is_empty());
    }
    while !state.closed && state.buf.len() as i64 >= chan.cap {
        state = chan.cv.wait(state).unwrap_or_else(|e| e.into_inner());
    }
    if state.closed {
        return Ok(false);
    }
    state.buf.push_back(value);
    chan.cv.notify_all();
    Ok(true)
}

fn chan_recv(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let chan = chan_of(host, block, need(block, args, 0, "chan_recv")?)?;
    let mut state = chan.state.lock().unwrap_or_else(|e| e.into_inner());
    while !state.closed && state.buf.is_empty() {
        state = chan.cv.wait(state).unwrap_or_else(|e| e.into_inner());
    }
    if let Some(value) = state.buf.pop_front() {
        chan.cv.notify_all();
        Ok(MirValue::from_send(value))
    } else {
        Ok(MirValue::i64(0))
    }
}

fn chan_select(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let (a, b) = {
        let inner = host.lock();
        let a = handle(block, need(block, args, 0, "chan_select")?, inner.chans.len())?;
        let b = handle(block, need(block, args, 1, "chan_select")?, inner.chans.len())?;
        (Arc::clone(&inner.chans[a]), Arc::clone(&inner.chans[b]))
    };
    loop {
        {
            let sa = a.state.lock().unwrap_or_else(|e| e.into_inner());
            let sb = b.state.lock().unwrap_or_else(|e| e.into_inner());
            if sa.closed {
                return Ok(MirValue::i64(0));
            }
            if sb.closed {
                return Ok(MirValue::i64(1));
            }
            if !sa.buf.is_empty() {
                return Ok(MirValue::i64(0));
            }
            if !sb.buf.is_empty() {
                return Ok(MirValue::i64(1));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn lock_file(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, "lock_file")?)?;
    let exclusive = matches!(need(block, args, 1, "lock_file")?.peel(), MirValue::Bool(true))
        || as_int(block, need(block, args, 1, "lock_file")?).unwrap_or(0) != 0;
    let wait = matches!(need(block, args, 2, "lock_file")?.peel(), MirValue::Bool(true))
        || as_int(block, need(block, args, 2, "lock_file")?).unwrap_or(0) != 0;
    if std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .is_err()
    {
        return Ok(MirValue::i64(-1));
    }
    loop {
        let mut inner = host.lock();
        if let Some(slot) = inner.file_locks.iter().find(|slot| slot.path == path) {
            let busy = if exclusive {
                slot.exclusive || slot.shared > 0
            } else {
                slot.exclusive
            };
            if busy {
                drop(inner);
                if wait {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                return Ok(MirValue::i64(-2));
            }
        }
        if let Some(slot) = inner.file_locks.iter_mut().find(|slot| slot.path == path) {
            if exclusive {
                slot.exclusive = true;
            } else {
                slot.shared += 1;
            }
        } else {
            inner.file_locks.push(FileLockSlot {
                path: path.clone(),
                exclusive,
                shared: if exclusive { 0 } else { 1 },
            });
        }
        let handle = inner
            .file_locks
            .iter()
            .position(|slot| slot.path == path)
            .map(|i| i as i64 + 1)
            .unwrap_or(-1);
        return Ok(MirValue::i64(handle));
    }
}

fn unlock_file(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let handle = as_int(block, need(block, args, 0, "unlock_file")?)?;
    let mut inner = host.lock();
    if handle < 1 || handle as usize > inner.file_locks.len() {
        return Ok(MirValue::i64(0));
    }
    let slot = &mut inner.file_locks[handle as usize - 1];
    if slot.exclusive {
        slot.exclusive = false;
        return Ok(MirValue::i64(1));
    }
    if slot.shared > 0 {
        slot.shared -= 1;
        return Ok(MirValue::i64(1));
    }
    Ok(MirValue::i64(0))
}

fn handle(block: BasicBlockId, value: &MirValue, len: usize) -> Result<usize, MirEvalError> {
    let id = as_int(block, value)?;
    if id < 1 || (id as usize) > len {
        return Err(MirEvalError::AssertionFailed {
            block,
            message: format!("invalid handle {id}"),
        });
    }
    Ok(id as usize - 1)
}
