//! Child-process builtins for the MIR host adapter.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{as_int, as_str, need};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::BasicBlockId;

pub(crate) struct ProcSlot {
    child: Child,
    stdin: Option<ChildStdin>,
    out: Arc<(Mutex<StreamBuf>, Condvar)>,
    err: Arc<(Mutex<StreamBuf>, Condvar)>,
}

struct StreamBuf {
    data: Vec<u8>,
    pos: usize,
    eof: bool,
}

pub(super) fn dispatch(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    match name {
        "proc_spawn" | "proc_spawn_pty" => spawn(host, block, args),
        "proc_wait" => wait(host, block, args),
        "proc_read" => read(host, block, args),
        "proc_write" => write_stdin(host, block, args),
        "proc_kill" => kill(host, block, args),
        "proc_close" => close(host, block, args),
        "proc_pty_resize" => Ok(MirValue::i64(0)),
        "ae_proc_wait_read_ffi" => wait_read(host, block, args),
        other => Err(MirEvalError::UnknownFunction {
            block,
            name: other.to_string(),
        }),
    }
}

fn spawn(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let command = as_str(block, need(block, args, 0, "proc_spawn")?)?;
    let mut cmd = shell_command(&command);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| trap(block, e))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or_else(|| trap(block, "proc_spawn: missing stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| trap(block, "proc_spawn: missing stderr"))?;
    let out = Arc::new((Mutex::new(StreamBuf::new()), Condvar::new()));
    let err = Arc::new((Mutex::new(StreamBuf::new()), Condvar::new()));
    spawn_reader(stdout, Arc::clone(&out));
    spawn_reader(stderr, Arc::clone(&err));
    let mut inner = host.lock();
    inner.procs.push(Some(ProcSlot {
        child,
        stdin,
        out,
        err,
    }));
    Ok(MirValue::i64(inner.procs.len() as i64))
}

fn spawn_reader(mut pipe: impl Read + Send + 'static, dest: Arc<(Mutex<StreamBuf>, Condvar)>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => {
                    let (lock, cv) = &*dest;
                    lock.lock().unwrap_or_else(|e| e.into_inner()).eof = true;
                    cv.notify_all();
                    break;
                }
                Ok(n) => {
                    let (lock, cv) = &*dest;
                    lock.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .data
                        .extend_from_slice(&buf[..n]);
                    cv.notify_all();
                }
                Err(_) => {
                    let (lock, cv) = &*dest;
                    lock.lock().unwrap_or_else(|e| e.into_inner()).eof = true;
                    cv.notify_all();
                    break;
                }
            }
        }
    });
}

fn wait(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let id = proc_id(block, need(block, args, 0, "proc_wait")?)?;
    let mut inner = host.lock();
    let slot = inner
        .procs
        .get_mut(id)
        .and_then(|s| s.as_mut())
        .ok_or_else(|| trap(block, "proc_wait on a closed handle"))?;
    let status = slot.child.wait().map_err(|e| trap(block, e))?;
    Ok(MirValue::i64(status.code().unwrap_or(1) as i64))
}

fn read(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let which = as_int(block, need(block, args, 1, "proc_read")?)?;
    let limit = as_int(block, need(block, args, 2, "proc_read")?)?.max(0) as usize;
    let stream = stream_of(host, block, need(block, args, 0, "proc_read")?, which)?;
    let (lock, cv) = &*stream;
    let mut buf = lock.lock().unwrap_or_else(|e| e.into_inner());
    while buf.pos == buf.data.len() && !buf.eof {
        buf = cv.wait(buf).unwrap_or_else(|e| e.into_inner());
    }
    let take = (buf.data.len() - buf.pos).min(limit);
    let text = String::from_utf8_lossy(&buf.data[buf.pos..buf.pos + take]).into_owned();
    buf.pos += take;
    Ok(MirValue::String(text))
}

fn write_stdin(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let text = as_str(block, need(block, args, 1, "proc_write")?)?;
    let id = proc_id(block, need(block, args, 0, "proc_write")?)?;
    let mut inner = host.lock();
    let slot = inner
        .procs
        .get_mut(id)
        .and_then(|s| s.as_mut())
        .ok_or_else(|| trap(block, "proc_write on a closed handle"))?;
    let stdin = slot
        .stdin
        .as_mut()
        .ok_or_else(|| trap(block, "proc_write on a closed stdin"))?;
    stdin
        .write_all(text.as_bytes())
        .map_err(|e| trap(block, e))?;
    let _ = stdin.flush();
    Ok(MirValue::i64(text.len() as i64))
}

fn kill(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let id = proc_id(block, need(block, args, 0, "proc_kill")?)?;
    let mut inner = host.lock();
    let slot = inner
        .procs
        .get_mut(id)
        .and_then(|s| s.as_mut())
        .ok_or_else(|| trap(block, "proc_kill on a closed handle"))?;
    let _ = slot.child.kill();
    let status = slot.child.wait().map_err(|e| trap(block, e))?;
    Ok(MirValue::i64(status.code().unwrap_or(1) as i64))
}

fn close(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let id = proc_id(block, need(block, args, 0, "proc_close")?)?;
    let mut inner = host.lock();
    if let Some(slot) = inner.procs.get_mut(id)
        && let Some(mut live) = slot.take()
    {
        live.stdin.take();
        let _ = live.child.kill();
        let _ = live.child.wait();
    }
    Ok(MirValue::i64(0))
}

fn wait_read(
    host: &mut super::BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let which = as_int(block, need(block, args, 1, "ae_proc_wait_read_ffi")?)?;
    let timeout = as_int(block, need(block, args, 2, "ae_proc_wait_read_ffi")?)?;
    let stream = match stream_of(host, block, need(block, args, 0, "ae_proc_wait_read_ffi")?, which)
    {
        Ok(stream) => stream,
        Err(_) => return Ok(MirValue::i64(-1)),
    };
    let (lock, cv) = &*stream;
    let mut buf = lock.lock().unwrap_or_else(|e| e.into_inner());
    let started = Instant::now();
    loop {
        if buf.pos < buf.data.len() || buf.eof {
            return Ok(MirValue::i64(1));
        }
        if timeout == 0 {
            return Ok(MirValue::i64(0));
        }
        if timeout > 0 {
            let elapsed = started.elapsed();
            let budget = Duration::from_millis(timeout as u64);
            if elapsed >= budget {
                return Ok(MirValue::i64(0));
            }
            let (next, wait) = cv
                .wait_timeout(buf, budget - elapsed)
                .unwrap_or_else(|e| e.into_inner());
            buf = next;
            if wait.timed_out() && buf.pos == buf.data.len() && !buf.eof {
                return Ok(MirValue::i64(0));
            }
        } else {
            buf = cv.wait(buf).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn stream_of(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    handle: &MirValue,
    which: i128,
) -> Result<Arc<(Mutex<StreamBuf>, Condvar)>, MirEvalError> {
    let id = proc_id(block, handle)?;
    let inner = host.lock();
    let slot = inner
        .procs
        .get(id)
        .and_then(|s| s.as_ref())
        .ok_or_else(|| trap(block, "closed process handle"))?;
    Ok(if which == 2 {
        Arc::clone(&slot.err)
    } else {
        Arc::clone(&slot.out)
    })
}

fn proc_id(block: BasicBlockId, value: &MirValue) -> Result<usize, MirEvalError> {
    let id = as_int(block, value)?;
    if id < 1 {
        return Err(trap(block, "closed process handle"));
    }
    Ok(id as usize - 1)
}

impl StreamBuf {
    fn new() -> Self {
        Self {
            data: Vec::new(),
            pos: 0,
            eof: false,
        }
    }
}

fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd.exe");
        c.raw_arg(format!("/d /s /c \"{command}\""));
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    }
}

fn trap(block: BasicBlockId, err: impl ToString) -> MirEvalError {
    MirEvalError::AssertionFailed {
        block,
        message: err.to_string(),
    }
}
