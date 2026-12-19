use crate::frontend::*;

impl<'a> Parser<'a> {
    pub(super) fn try_lower_builtin_io(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        let result: Result<(Expr, Type), ae_span::Diagnostic> = match name {
                "now_ms" | "now_s" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((if name == "now_ms" { Expr::NowMs } else { Expr::NowS }, Type::Int(IntTy::I64)))
                }
                "sleep_ms" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (ms, ms_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if ms_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("sleep_ms expects an i64 duration"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::SleepMs(Box::new(ms)), Type::Int(IntTy::I64)))
                }
                "args" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::String));
                    Ok((Expr::Args(line, column), ty))
                }
                "read_stdin" | "read_stdin_line" | "cwd" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    let ty = self.prelude_type("ReadResult");
                    self.seek_scalar_offset(expression.range.end);
                    let built = if name == "read_stdin" {
                        Expr::ReadStdin(ty, line, column)
                    } else if name == "read_stdin_line" {
                        Expr::ReadLine(ty, line, column)
                    } else {
                        Expr::Cwd(ty, line, column)
                    };
                    Ok((built, ty))
                }
                "read_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("read_file expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ReadFile(Box::new(path), line, column), Type::String))
                }
                "read_file_bytes" | "try_read_file_bytes" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let ty = if name == "try_read_file_bytes" {
                        self.prelude_type("BytesResult")
                    } else {
                        Type::Vector(self.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64)))
                    };
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    let (offset, offset_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if offset_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail(&format!("{name} expects an i64 offset")));
                    }
                    let (limit, limit_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail(&format!("{name} expects an i64 limit")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ReadFileBytes(Box::new(path), Box::new(offset), Box::new(limit), ty, line, column), ty))
                }
                "write_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("write_file expects a string or string view argument"));
                    }
                    let (content, content_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(content_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("write_file expects a string or string view content"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::WriteFile(Box::new(path), Box::new(content), line, column), Type::Int(IntTy::I64)))
                }
                "write_stdout" | "write_stderr" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (content, content_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(content_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view argument")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let written = if name == "write_stdout" {
                        Expr::WriteStdout(Box::new(content))
                    } else {
                        Expr::WriteStderr(Box::new(content))
                    };
                    Ok((written, Type::Int(IntTy::I64)))
                }
                "path_exists" | "path_is_dir" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((if name == "path_exists" {
                        Expr::PathExists(Box::new(path), line, column)
                    } else {
                        Expr::PathIsDir(Box::new(path), line, column)
                    }, Type::Bool))
                }
                "path_join" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (directory, directory_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(directory_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("path_join expects a string directory"));
                    }
                    let (part, part_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(part_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("path_join expects a string name"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::PathJoin(Box::new(directory), Box::new(part), line, column), Type::String))
                }
                "path_name" | "path_parent" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((if name == "path_name" {
                        Expr::PathName(Box::new(path), line, column)
                    } else {
                        Expr::PathParent(Box::new(path), line, column)
                    }, Type::String))
                }
                "try_read_file" | "try_list_dir" | "try_file_info" | "try_read_link" | "try_real_path" | "env" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (ty, message) = match name {
                        "try_read_file" => (self.prelude_type("ReadResult"), "try_read_file expects a string path"),
                        "try_list_dir" => (self.prelude_type("DirResult"), "try_list_dir expects a string path"),
                        "try_file_info" => (self.prelude_type("FileResult"), "try_file_info expects a string path"),
                        "try_read_link" => (self.prelude_type("ReadResult"), "try_read_link expects a string path"),
                        "try_real_path" => (self.prelude_type("ReadResult"), "try_real_path expects a string path"),
                        _ => (self.prelude_type("ReadResult"), "env expects a string variable name"),
                    };
                    let (operand, operand_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(operand_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(message));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((match name {
                        "try_read_file" => Expr::TryReadFile(Box::new(operand), ty, line, column),
                        "try_list_dir" => Expr::TryListDir(Box::new(operand), ty, line, column),
                        "try_file_info" => Expr::TryFileInfo(Box::new(operand), ty, line, column),
                        "try_read_link" => Expr::TryReadLink(Box::new(operand), ty, line, column),
                        "try_real_path" => Expr::TryRealPath(Box::new(operand), ty, line, column),
                        _ => Expr::Env(Box::new(operand), ty, line, column),
                    }, ty))
                }
                "try_write_file" | "try_append_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let ty = self.prelude_type("WriteResult");
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    let (content, content_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(content_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view content")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((if name == "try_write_file" {
                        Expr::TryWriteFile(Box::new(path), Box::new(content), ty, line, column)
                    } else {
                        Expr::TryAppendFile(Box::new(path), Box::new(content), ty, line, column)
                    }, ty))
                }
                "try_copy_file" | "try_rename_path" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let ty = self.prelude_type("StatusResult");
                    let (from, from_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(from_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string source path")));
                    }
                    let (to, to_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(to_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail(&format!("{name} expects a string destination path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((if name == "try_copy_file" {
                        Expr::TryCopyFile(Box::new(from), Box::new(to), ty, line, column)
                    } else {
                        Expr::TryRenamePath(Box::new(from), Box::new(to), ty, line, column)
                    }, ty))
                }
                "try_symlink" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let ty = self.prelude_type("StatusResult");
                    let (target, target_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(target_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("try_symlink expects a string target"));
                    }
                    let (link, link_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(link_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("try_symlink expects a string link path"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::TrySymlink(Box::new(target), Box::new(link), ty, line, column), ty))
                }
                "try_remove_file" | "try_remove_dir" | "try_create_dir" | "set_cwd" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let ty = self.prelude_type("StatusResult");
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((match name {
                        "try_remove_file" => Expr::TryRemoveFile(Box::new(path), ty, line, column),
                        "try_remove_dir" => Expr::TryRemoveDir(Box::new(path), ty, line, column),
                        "try_create_dir" => Expr::TryCreateDir(Box::new(path), ty, line, column),
                        _ => Expr::SetCwd(Box::new(path), ty, line, column),
                    }, ty))
                }
                _ => return Ok(None),
        };
        Ok(Some(result?))
    }
}
