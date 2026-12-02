use std::{env, fs, path::{Path, PathBuf}};

mod bench;
mod build;
mod doc;
mod run;
mod test;

pub(super) use bench::{bench_command, locate_message};
pub(super) use build::build_c;
pub(super) use doc::{doc_render, doc_test};
pub(super) use run::run_source;
pub(super) use test::run_tests;

/// A toolchain failure with the exit code it maps to. Usage errors exit 2 and
/// everything else exits 1, so a script can tell "you called it wrong" from
/// "your program is wrong" without parsing stderr.
pub(super) struct Failure {
    pub(super) code: u8,
    pub(super) message: String,
}

impl Failure {
    pub(super) fn usage(message: impl Into<String>) -> Self {
        Self { code: 2, message: message.into() }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { code: 1, message }
    }
}

/// Literal messages are command-line misuse (a bad path, a bad flag); compile
/// and build failures arrive as owned strings from the compiler and exit 1.
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::usage(message.to_owned())
    }
}

pub(crate) struct TempDir(pub(crate) PathBuf);
impl TempDir {
    pub(crate) fn create(parent: &Path) -> Result<Self, String> {
        for counter in 0..1000 {
            let path = parent.join(format!(".ae-{}-{counter}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("cannot create temporary directory in {}: {e}", parent.display())),
            }
        }
        Err("cannot allocate temporary directory".into())
    }
}
impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

pub(super) fn timings_enabled() -> bool { env::var_os("AE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1")) }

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
pub(super) fn diagnostic_json(message: &str) -> String {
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

pub(super) fn structured_diagnostic_json(diagnostic: &ae_compiler::frontend::FrontendDiagnostic) -> String {
    let location = diagnostic.primary.as_ref().map(|label| &label.span);
    let file = location.and_then(|span| span.file.as_ref())
        .map_or("null".to_owned(), |file| format!("\"{}\"", json_escape(file)));
    let line = location.map_or("null".to_owned(), |span| span.line.to_string());
    let column = location.map_or("null".to_owned(), |span| span.column.to_string());
    let byte_start = location.map_or("null".to_owned(), |span| span.range.start.to_string());
    let byte_end = location.map_or("null".to_owned(), |span| span.range.end.to_string());
    let code = diagnostic.code.as_ref().map_or("null".to_owned(), |code| format!("\"{}\"", json_escape(code)));
    let suggestions = diagnostic.suggestions.iter().map(|s| format!("\"{}\"", json_escape(s))).collect::<Vec<_>>().join(",");
    let secondary = diagnostic.secondary.iter().map(|label| {
        let span = &label.span;
        let file = span.file.as_ref().map_or("null".to_owned(), |file| format!("\"{}\"", json_escape(file)));
        let message = label.message.as_ref().map_or("null".to_owned(), |message| format!("\"{}\"", json_escape(message)));
        format!("{{\"file\":{file},\"line\":{},\"column\":{},\"byte_start\":{},\"byte_end\":{},\"message\":{message}}}", span.line, span.column, span.range.start, span.range.end)
    }).collect::<Vec<_>>().join(",");
    format!("{{\"file\":{file},\"line\":{line},\"column\":{column},\"message\":\"{}\",\"byte_start\":{byte_start},\"byte_end\":{byte_end},\"code\":{code},\"suggestions\":[{suggestions}],\"secondary\":[{secondary}]}}", json_escape(&diagnostic.message))
}
