//! Native plugin host intrinsics.

use super::IntrinsicCall;
use crate::CodegenError;
use crate::emit::expr::{finish_value_releasing, string_temp_releases};
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    _types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall {
        body,
        name,
        args,
        arg_exprs,
        destination,
        target,
        span,
        ..
    } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    let releases = string_temp_releases(body, args);
    let value = match name {
        "plugin_open" => format!(
            "ae_plugin_open({}, (size_t){line}, (size_t){column})",
            arg_exprs.first().map(String::as_str).unwrap_or("\"\"")
        ),
        "plugin_call" => format!(
            "ae_plugin_call({}, {}, {}, (size_t){line}, (size_t){column})",
            arg_exprs.first().map(String::as_str).unwrap_or("0"),
            arg_exprs.get(1).map(String::as_str).unwrap_or("\"\""),
            arg_exprs.get(2).map(String::as_str).unwrap_or("\"\""),
        ),
        "plugin_close" => format!(
            "ae_plugin_close({}, (size_t){line}, (size_t){column})",
            arg_exprs.first().map(String::as_str).unwrap_or("0")
        ),
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("plugin intrinsic '{other}' is not supported"),
            });
        }
    };
    finish_value_releasing(out, body, _types, destination, target, &value, &releases)
}
