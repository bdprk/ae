//! Filesystem, path, environment, clock, stdin, and subprocess expression evaluation.

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, Write as _};

use super::super::*;

pub(super) fn eval_io_os_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    match expr {
        Expr::ReadFile(path, line, col) => {
            let Some(p) = path_string(eval_expr(env, path, locals, caller_locals, false)?) else {
                return Err(Flow::Trap("internal: path operand".to_owned()));
            };
            match std::fs::read_to_string(&p) {
                Ok(text) => Ok(Val::Str(text)),
                Err(_) => Err(trap("cannot read file", *line, *col)),
            }
        }
        Expr::TryReadFile(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::read_to_string(&p) {
                Ok(text) => result_value(env, ty, true, vec![Val::Str(text)]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::ReadFileBytes(path, offset, limit, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let off = match eval_expr(env, offset, locals, caller_locals, false)? {
                Val::Int(v) => v,
                _ => return Err(Flow::Trap("internal: read offset".to_owned())),
            };
            let lim = match eval_expr(env, limit, locals, caller_locals, false)? {
                Val::Int(v) => v,
                _ => return Err(Flow::Trap("internal: read limit".to_owned())),
            };
            let fail_with = |ty: &Type, message: &'static str| -> Result<Val, Flow> {
                match ty {
                    Type::Enum(..) => {
                        result_value(env, ty, false, vec![Val::Str(message.to_owned())])
                    }
                    _ => Err(trap(message, 0, 0)),
                }
            };
            if off < 0 {
                return fail_with(ty, "negative file read offset");
            }
            if lim < 0 {
                return fail_with(ty, "negative file read limit");
            }
            let mut file = match std::fs::File::open(&p) {
                Ok(file) => file,
                Err(_) => return fail_with(ty, "cannot open file"),
            };
            if file.seek(std::io::SeekFrom::Start(off as u64)).is_err() {
                return fail_with(ty, "cannot seek file");
            }
            let mut bytes: Vec<i64> = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut remaining = lim.max(0) as u64;
            loop {
                if remaining == 0 {
                    break;
                }
                let want = chunk.len().min(remaining as usize);
                let read = match file.read(&mut chunk[..want]) {
                    Ok(read) => read,
                    Err(_) => return fail_with(ty, "cannot read file"),
                };
                if read == 0 {
                    break;
                }
                bytes.extend(chunk[..read].iter().map(|byte| *byte as i64));
                remaining -= read as u64;
                if read < want {
                    break;
                }
            }
            match ty {
                Type::Enum(..) => result_value(env, ty, true, vec![Val::VecI(bytes)]),
                _ => Ok(Val::VecI(bytes)),
            }
        }
        Expr::WriteFile(path, text, line, col) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::write(&p, &t) {
                Ok(()) => Ok(Val::Int(t.len() as i64)),
                Err(_) => Err(trap("cannot write file", *line, *col)),
            }
        }
        Expr::WriteStdout(text) => {
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            env.out.push_str(&t);
            Ok(Val::Int(t.len() as i64))
        }
        Expr::WriteStderr(text) => {
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            let mut stderr = std::io::stderr();
            let _ = stderr.write_all(t.as_bytes());
            let _ = stderr.flush();
            Ok(Val::Int(t.len() as i64))
        }
        Expr::SleepMs(ms) => {
            let amount = match eval_expr(env, ms, locals, caller_locals, false)? {
                Val::Int(value) => value,
                _ => return Err(Flow::Trap("internal: sleep duration".to_owned())),
            };
            if amount > 0 {
                std::thread::sleep(std::time::Duration::from_millis(amount as u64));
                Ok(Val::Int(amount))
            } else {
                Ok(Val::Int(0))
            }
        }
        Expr::TryWriteFile(path, text, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::write(&p, &t) {
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
                Ok(()) => result_value(env, ty, true, vec![Val::Int(t.len() as i64)]),
            }
        }
        Expr::TryAppendFile(path, text, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                Ok(mut file) => match file.write_all(t.as_bytes()) {
                    Ok(()) => result_value(env, ty, true, vec![Val::Int(t.len() as i64)]),
                    Err(error) => {
                        result_value(env, ty, false, vec![Val::Str(os_error_text(&error))])
                    }
                },
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryListDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::read_dir(&p) {
                Ok(entries) => {
                    let mut names: Vec<String> = entries
                        .filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .collect();
                    names.sort();
                    result_value(env, ty, true, vec![Val::VecS(names)])
                }
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::PathExists(path, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            Ok(Val::Bool(std::path::Path::new(&p).exists()))
        }
        Expr::PathIsDir(path, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            Ok(Val::Bool(std::path::Path::new(&p).is_dir()))
        }
        Expr::TryFileInfo(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::metadata(&p) {
                Ok(meta) => {
                    let size = meta.len() as i64;
                    let modified = meta
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    let is_dir = meta.is_dir();
                    let sid = payload_struct_of(env, "FileInfo").ok_or_else(|| {
                        Flow::Trap("internal: FileInfo payload struct missing".to_owned())
                    })?;
                    let info = Val::Struct(
                        sid,
                        HashMap::from([
                            ("size".to_owned(), Val::Int(size)),
                            ("mtime".to_owned(), Val::Int(modified)),
                            ("is_dir".to_owned(), Val::Bool(is_dir)),
                        ]),
                    );
                    result_value(env, ty, true, vec![info])
                }
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryCopyFile(from, to, ty, ..) => {
            let from = path_operand(eval_expr(env, from, locals, caller_locals, false))?;
            let to = path_operand(eval_expr(env, to, locals, caller_locals, false))?;
            match std::fs::copy(&from, &to) {
                Ok(_) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryReadLink(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::read_link(&p) {
                Ok(target) => result_value(env, ty, true, vec![Val::Str(target.to_string_lossy().to_string())]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRealPath(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::canonicalize(&p) {
                Ok(target) => result_value(env, ty, true, vec![Val::Str(target.to_string_lossy().to_string())]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TrySymlink(target, link, ty, ..) => {
            let t = path_operand(eval_expr(env, target, locals, caller_locals, false))?;
            let l = path_operand(eval_expr(env, link, locals, caller_locals, false))?;
            #[cfg(unix)]
            let created = std::os::unix::fs::symlink(&t, &l);
            #[cfg(windows)]
            let created = std::os::windows::fs::symlink_file(&t, &l)
                .or_else(|_| std::os::windows::fs::symlink_dir(&t, &l));
            match created {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRenamePath(from, to, ty, ..) => {
            let from = path_operand(eval_expr(env, from, locals, caller_locals, false))?;
            let to = path_operand(eval_expr(env, to, locals, caller_locals, false))?;
            match std::fs::rename(&from, &to) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRemoveFile(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::remove_file(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRemoveDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::remove_dir(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryCreateDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::create_dir_all(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::SetCwd(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::env::set_current_dir(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => {
                    result_value(env, ty, false, vec![Val::Str(format!("cannot set cwd: {error}"))])
                }
            }
        }
        Expr::PathJoin(dir, name, ..) => {
            let d = path_operand(eval_expr(env, dir, locals, caller_locals, false))?;
            let n = path_operand(eval_expr(env, name, locals, caller_locals, false))?;
            if n.is_empty() {
                return Ok(Val::Str(d));
            }
            if d.is_empty() {
                return Ok(Val::Str(n));
            }
            if path_is_absolute(&n) {
                return Ok(Val::Str(n));
            }
            let separated = d.chars().last().map(is_separator).unwrap_or(false);
            if separated {
                return Ok(Val::Str(format!("{d}{n}")));
            }
            Ok(Val::Str(format!("{d}/{n}")))
        }
        Expr::PathName(path, ..) => Ok(Val::Str(path_name(&path_operand(eval_expr(
            env,
            path,
            locals,
            caller_locals,
            false,
        ))?))),
        Expr::PathParent(path, ..) => Ok(Val::Str(path_parent(&path_operand(eval_expr(
            env,
            path,
            locals,
            caller_locals,
            false,
        ))?))),
        Expr::Args(..) => Ok(Val::VecS(env.args.clone())),
        Expr::NowS => {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Val::Int(millis / 1000))
        }
        Expr::NowMs => {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Val::Int(millis))
        }
        Expr::RunCommand(program, vid, ..) => {
            let program = path_operand(eval_expr(env, program, locals, caller_locals, false))?;
            let args: Vec<String> = match read_var(locals, caller_locals, *vid, 0, 0)? {
                Val::VecS(v) => v,
                _ => return Err(Flow::Trap("internal: run_command argv".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "CommandResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            let output = std::process::Command::new(&program).args(&args).output();
            match output {
                Ok(out) => {
                    if out.status.success() {
                        let sid = payload_struct_of(env, "CommandOutput").ok_or_else(|| {
                            Flow::Trap("internal: CommandOutput payload struct missing".to_owned())
                        })?;
                        let result = Val::Struct(
                            sid,
                            HashMap::from([
                                (
                                    "status".to_owned(),
                                    Val::Int(out.status.code().unwrap_or(0) as i64),
                                ),
                                (
                                    "output".to_owned(),
                                    Val::Str(String::from_utf8_lossy(&out.stdout).to_string()),
                                ),
                            ]),
                        );
                        Ok(Val::Enum(eid, ok, vec![result]))
                    } else {
                        Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(String::from_utf8_lossy(&out.stdout).to_string())],
                        ))
                    }
                }
                Err(error) => {
                    let status = error.raw_os_error().unwrap_or(0);
                    Ok(Val::Enum(
                        eid,
                        err,
                        vec![Val::Str(format!(
                            "cannot start the program (status {status})"
                        ))],
                    ))
                }
            }
        }
        Expr::Env(variable, ty, ..) => {
            let name = path_operand(eval_expr(env, variable, locals, caller_locals, false))?;
            match std::env::var(&name) {
                Ok(value) => result_value(env, ty, true, vec![Val::Str(value)]),
                Err(std::env::VarError::NotPresent) => result_value(
                    env,
                    ty,
                    false,
                    vec![Val::Str("environment variable not found".to_owned())],
                ),
                Err(error) => result_value(
                    env,
                    ty,
                    false,
                    vec![Val::Str(format!("environment variable: {error}"))],
                ),
            }
        }
        Expr::ReadStdin(ty, ..) => {
            let mut text = String::new();
            match std::io::stdin().read_to_string(&mut text) {
                Ok(_) => result_value(env, ty, true, vec![Val::Str(text)]),
                Err(error) => result_value(
                    env,
                    ty,
                    false,
                    vec![Val::Str(format!("cannot read stdin: {error}"))],
                ),
            }
        }
        Expr::ReadLine(ty, ..) => {
            let mut line = String::new();
            let read = std::io::stdin().read_line(&mut line);
            match read {
                Ok(0) => result_value(env, ty, false, vec![Val::Str("end of input".to_owned())]),
                Ok(_) => result_value(
                    env,
                    ty,
                    true,
                    vec![Val::Str(line.trim_end_matches(['\r', '\n']).to_owned())],
                ),
                Err(error) => result_value(
                    env,
                    ty,
                    false,
                    vec![Val::Str(format!("cannot read stdin: {error}"))],
                ),
            }
        }
        Expr::Cwd(ty, ..) => match std::env::current_dir() {
            Ok(dir) => result_value(
                env,
                ty,
                true,
                vec![Val::Str(dir.to_string_lossy().to_string())],
            ),
            Err(error) => result_value(
                env,
                ty,
                false,
                vec![Val::Str(format!("cannot read the working directory: {error}"))],
            ),
        },
        _ => Err(Flow::Trap("internal: unexpected io/os expression".to_owned())),
    }
}

/// The platform message a hosted call reports. The C runtime hands back
/// `strerror` text, which is the POSIX spelling and never localized; Rust's
/// `io::Error` text follows the host locale, so the kinds the language
/// classifies are spelled here and the rest keep the host text.
fn os_error_text(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory".to_owned(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".to_owned(),
        std::io::ErrorKind::AlreadyExists => "File exists".to_owned(),
        _ => error.to_string(),
    }
}
