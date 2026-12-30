use crate::frontend::*;

impl<'a> Parser<'a> {
    pub(super) fn try_lower_builtin_io(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        let runtime = |op, args, ty| (Expr::RuntimeCall(op, args, ty, line, column), ty);
        let result: Result<(Expr, Type), ae_span::Diagnostic> = match name {
                "now_ms" | "now_s" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    let op = if name == "now_ms" { "now_ms" } else { "now_s" };
                    Ok(runtime(op, vec![], Type::Int(IntTy::I64)))
                }
                "sleep_ms" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (ms, ms_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if ms_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("sleep_ms expects an i64 duration"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok(runtime("sleep_ms", vec![ms], Type::Int(IntTy::I64)))
                }
                "args" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::String));
                    Ok(runtime("args", vec![], ty))
                }
                "read_stdin" | "read_stdin_line" | "cwd" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    let ty = self.prelude_type("ReadResult");
                    self.seek_scalar_offset(expression.range.end);
                    let op = match name {
                        "read_stdin" => "read_stdin",
                        "read_stdin_line" => "read_stdin_line",
                        _ => "cwd",
                    };
                    Ok(runtime(op, vec![], ty))
                }
                "read_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("read_file expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok(runtime("read_file", vec![path], Type::String))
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
                    Ok(runtime("read_file_bytes", vec![path, offset, limit], ty))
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
                    Ok(runtime("write_file", vec![path, content], Type::Int(IntTy::I64)))
                }
                "write_stdout" | "write_stderr" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (content, content_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(content_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view argument")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let op = if name == "write_stdout" { "write_stdout" } else { "write_stderr" };
                    Ok(runtime(op, vec![content], Type::Int(IntTy::I64)))
                }
                "path_exists" | "path_is_dir" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let op = if name == "path_exists" { "path_exists" } else { "path_is_dir" };
                    Ok(runtime(op, vec![path], Type::Bool))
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
                    Ok(runtime("path_join", vec![directory, part], Type::String))
                }
                "path_name" | "path_parent" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let op = if name == "path_name" { "path_name" } else { "path_parent" };
                    Ok(runtime(op, vec![path], Type::String))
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
                    let op = match name {
                        "try_read_file" => "read_file",
                        "try_list_dir" => "list_dir",
                        "try_file_info" => "file_info",
                        "try_read_link" => "read_link",
                        "try_real_path" => "real_path",
                        _ => "env",
                    };
                    Ok(runtime(op, vec![operand], ty))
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
                    let op = if name == "try_write_file" { "write_file" } else { "append_file" };
                    Ok(runtime(op, vec![path, content], ty))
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
                    let op = if name == "try_copy_file" { "copy_file" } else { "rename_path" };
                    Ok(runtime(op, vec![from, to], ty))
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
                    Ok(runtime("symlink", vec![target, link], ty))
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
                    let op = match name {
                        "try_remove_file" => "remove_file",
                        "try_remove_dir" => "remove_dir",
                        "try_create_dir" => "create_dir",
                        _ => "set_cwd",
                    };
                    Ok(runtime(op, vec![path], ty))
                }
                _ => return Ok(None),
        };
        Ok(Some(result?))
    }
}
