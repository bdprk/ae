use std::{fs, path::PathBuf, time::Instant};

use ae_compiler::frontend;

use crate::{package, render};

use super::timings_enabled;

pub(super) fn run_check_json(
    source: Result<PathBuf, String>,
    entry_options: package::EntryOptions,
) -> u8 {
    // Editor diagnostics: one structured array on stdout, nothing else.
    // Success prints `[]`; lexical recovery may return multiple errors.
    let started = Instant::now();
    #[allow(clippy::result_large_err)]
    let report = match source
        .and_then(|path| package::entry_path_with(&path, entry_options))
        .map_err(frontend::FrontendError::Legacy)
        .and_then(|entry| frontend::check_path_diagnostics_with_imports(&entry.path, &entry.imports))
    {
        Ok(()) => "[]".to_owned(),
        Err(frontend::FrontendError::Legacy(message)) => format!("[{}]", diagnostic_json(&message)),
        Err(frontend::FrontendError::Diagnostic(diagnostic)) => {
            format!("[{}]", structured_diagnostic_json(&diagnostic))
        }
        Err(
            frontend::FrontendError::Diagnostics(diagnostics)
            | frontend::FrontendError::LexDiagnostics(diagnostics),
        ) => format!(
            "[{}]",
            diagnostics
                .iter()
                .map(structured_diagnostic_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    println!("{report}");
    if timings_enabled() {
        eprintln!(
            "ae timing: frontend_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    if report == "[]" { 0 } else { 1 }
}

pub(super) fn run_check_render(
    source: Result<PathBuf, String>,
    entry_options: package::EntryOptions,
) -> u8 {
    #[allow(clippy::result_large_err)]
    let outcome = source
        .and_then(|path| package::entry_path_with(&path, entry_options))
        .map_err(frontend::FrontendError::Legacy)
        .and_then(|entry| frontend::check_path_diagnostic_with_imports(&entry.path, &entry.imports));
    match outcome {
        Ok(()) => 0,
        Err(frontend::FrontendError::Legacy(message)) => {
            eprintln!("ae: {message}");
            1
        }
        Err(error) => {
            let diagnostics: Vec<frontend::FrontendDiagnostic> = match error {
                frontend::FrontendError::Diagnostic(diagnostic) => vec![diagnostic],
                frontend::FrontendError::Diagnostics(diagnostics)
                | frontend::FrontendError::LexDiagnostics(diagnostics) => diagnostics,
                frontend::FrontendError::Legacy(_) => unreachable!("handled above"),
            };
            let mut file_cache: std::collections::HashMap<&str, Option<String>> =
                std::collections::HashMap::new();
            for diagnostic in &diagnostics {
                eprintln!("ae: {diagnostic}");
                let Some(label) = &diagnostic.primary else {
                    continue;
                };
                let span = &label.span;
                let Some(file) = &span.file else { continue };
                let text = file_cache
                    .entry(file.as_str())
                    .or_insert_with(|| fs::read_to_string(file).ok());
                let Some(text) = text.as_deref() else {
                    continue;
                };
                if let Some(snippet) =
                    render::render_snippet(text, span.line, span.range.start, span.range.end)
                {
                    eprintln!("{snippet}");
                }
            }
            1
        }
    }
}

/// Escapes a string for JSON output. The project has no dependencies by
/// design, so the escaping is spelled out: quotes, backslashes (paths on
/// Windows are full of them), and control characters.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Splits one fail-fast diagnostic into its structured parts. The format is
/// `file:line:column: message` (or `line:column: message` for sources with no
/// file name); a message that does not parse becomes a whole-string
/// diagnostic rather than a mangled one.
fn diagnostic_json(message: &str) -> String {
    let (at, rest) = match message.split_once(": ") {
        Some((at, rest)) => (at, rest),
        None => return format!("{{\"file\":null,\"line\":null,\"column\":null,\"message\":\"{}\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}}", json_escape(message)),
    };
    let parts: Vec<&str> = at.split(':').collect();
    let (file, line, column): (Option<String>, Option<usize>, Option<usize>) = match parts.as_slice() {
        [file, line, column] => (Some((*file).to_owned()), line.parse().ok(), column.parse().ok()),
        // A Windows drive letter splits the path into two pieces
        // (`D` + `\用户\...`); rejoin them.
        [drive, file, line, column] if drive.len() == 1 && (file.starts_with('\\') || file.starts_with('/')) =>
            (Some(format!("{drive}:{file}")), line.parse().ok(), column.parse().ok()),
        [line, column] => (None, line.parse().ok(), column.parse().ok()),
        _ => (None, None, None),
    };
    // A location that does not parse is a formatting bug or a foreign
    // message; reporting the whole text beats reporting a mangled position.
    let (Some(line), Some(column)) = (line, column) else {
        return format!("{{\"file\":null,\"line\":null,\"column\":null,\"message\":\"{}\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}}", json_escape(message));
    };
    format!("{{\"file\":{},\"line\":{line},\"column\":{column},\"message\":\"{}\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}}",
        file.as_ref().map_or("null".to_owned(), |f| format!("\"{}\"", json_escape(f))),
        json_escape(rest))
}

fn structured_diagnostic_json(diagnostic: &frontend::FrontendDiagnostic) -> String {
    let location = diagnostic.primary.as_ref().map(|label| &label.span);
    let file = location
        .and_then(|span| span.file.as_ref())
        .map_or("null".to_owned(), |file| {
            format!("\"{}\"", json_escape(file))
        });
    let line = location.map_or("null".to_owned(), |span| span.line.to_string());
    let column = location.map_or("null".to_owned(), |span| span.column.to_string());
    let byte_start = location.map_or("null".to_owned(), |span| span.range.start.to_string());
    let byte_end = location.map_or("null".to_owned(), |span| span.range.end.to_string());
    let code = diagnostic.code.as_ref().map_or("null".to_owned(), |code| {
        format!("\"{}\"", json_escape(code))
    });
    let suggestions = diagnostic
        .suggestions
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect::<Vec<_>>()
        .join(",");
    let secondary = diagnostic
        .secondary
        .iter()
        .map(|label| {
            let span = &label.span;
            let file = span
                .file
                .as_ref()
                .map_or("null".to_owned(), |file| format!("\"{}\"", json_escape(file)));
            let message = label.message.as_ref().map_or("null".to_owned(), |message| {
                format!("\"{}\"", json_escape(message))
            });
            format!(
                "{{\"file\":{file},\"line\":{},\"column\":{},\"byte_start\":{},\"byte_end\":{},\"message\":{message}}}",
                span.line, span.column, span.range.start, span.range.end
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"file\":{file},\"line\":{line},\"column\":{column},\"message\":\"{}\",\"byte_start\":{byte_start},\"byte_end\":{byte_end},\"code\":{code},\"suggestions\":[{suggestions}],\"secondary\":[{secondary}]}}",
        json_escape(&diagnostic.message)
    )
}

#[cfg(test)]
mod tests {
    use super::diagnostic_json;

    #[test]
    fn diagnostics_split_into_structured_parts() {
        let json = diagnostic_json("src/main.ae:3:14: unknown variable 'x'");
        assert_eq!(json, "{\"file\":\"src/main.ae\",\"line\":3,\"column\":14,\"message\":\"unknown variable 'x'\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
        // No file name (in-memory sources).
        let json = diagnostic_json("2:5: assertion failed");
        assert_eq!(json, "{\"file\":null,\"line\":2,\"column\":5,\"message\":\"assertion failed\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
    }

    #[test]
    fn non_location_messages_survive_whole() {
        // "program must define exactly one main function (found 0)" has a
        // colon but no numbers; a foreign message has no colon at all.
        let json = diagnostic_json("program must define exactly one main function (found 0)");
        assert!(json.contains("\"file\":null") && json.contains("\"line\":null"), "{json}");
        assert!(json.contains("(found 0)"), "{json}");
        let json = diagnostic_json("no colons at all");
        assert!(json.contains("\"message\":\"no colons at all\""), "{json}");
    }

    #[test]
    fn windows_paths_and_quotes_are_escaped() {
        // Backslashes (Windows paths), quotes and a non-ASCII name all pass
        // through the escaper unchanged in meaning.
        let json = diagnostic_json("D:\\用户\\trevv\\main.ae:1:1: cannot read \"input\": missing");
        assert_eq!(json,
            "{\"file\":\"D:\\\\用户\\\\trevv\\\\main.ae\",\"line\":1,\"column\":1,\"message\":\"cannot read \\\"input\\\": missing\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
    }
}
