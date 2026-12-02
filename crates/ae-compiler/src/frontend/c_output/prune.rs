//! C runtime unit splitting, reachability pruning, and Win32 header gating.

use std::fmt::Write as _;

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::frontend) enum CScan { Code, Str, Char, Block }

/// Count braces outside strings, character literals and comments. Runtime code
/// contains JSON examples and format strings, so a literal '{' must never be
/// mistaken for the start of a function body.
pub(in crate::frontend) fn c_brace_delta(line: &str, state: &mut CScan) -> i32 {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut delta = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        match *state {
            CScan::Block => { if b == b'*' && next == b'/' { *state = CScan::Code; i += 2; } else { i += 1; } }
            CScan::Str => { if b == b'\\' { i += 2; } else { if b == b'"' { *state = CScan::Code; } i += 1; } }
            CScan::Char => { if b == b'\\' { i += 2; } else { if b == b'\'' { *state = CScan::Code; } i += 1; } }
            CScan::Code => {
                if b == b'/' && next == b'*' { *state = CScan::Block; i += 2; }
                else if b == b'/' && next == b'/' { break; }
                else if b == b'"' { *state = CScan::Str; i += 1; }
                else if b == b'\'' { *state = CScan::Char; i += 1; }
                else { if b == b'{' { delta += 1; } else if b == b'}' { delta -= 1; } i += 1; }
            }
        }
    }
    delta
}

/// Recognise the single-line `static <ret> ae_xxx(<args>) {` form used by
/// every runtime function. Returns (specifier prefix, signature, name, tail).
/// The parameter list is matched by parenthesis depth, so a function-pointer
/// parameter (`void (*drop)(void *)`) does not end the signature early — an
/// early `)` would hide the whole function from the pruner and drag its body
/// into an always-kept text unit.
pub(in crate::frontend) fn runtime_function_start(line: &str) -> Option<(&str, &str, &str, &str)> {
    let at = line.find("static ")?;
    let head = &line[..at];
    if !head.trim().is_empty() && head.trim() != "_Noreturn" { return None; }
    let rest = &line[at + "static ".len()..];
    let open = rest.find('(')?;
    let mut depth = 0i32;
    let mut close = None;
    for (index, byte) in rest.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + index);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let brace = close + rest[close..].find('{')?;
    if !rest[close + 1..brace].trim().is_empty() { return None; }
    let name = &rest[..open];
    let name = &name[name.rfind("ae_")?..];
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return None; }
    Some((head, rest[..brace].trim_end(), name, &rest[brace + 1..]))
}

/// Split the runtime prefix into top-level units. `Some(name)` is a complete
/// function definition; `None` is any other text (includes, macros, typedefs,
/// static data, comments) that must be kept verbatim. Anything not recognised
/// as a function lands in a `None` unit, which is the conservative outcome.
pub(in crate::frontend) fn runtime_units(prefix: &str) -> Vec<(Option<String>, String)> {
    let mut units: Vec<(Option<String>, String)> = Vec::new();
    let mut pending = String::new();
    // A `// unit: <name>` line names the non-function region that follows
    // (typedefs, globals): the region becomes one prune unit kept only when
    // something reachable names it, instead of riding along with the
    // always-emitted header text. The name spans the region's functions too
    // (every pending chunk inside carries it), because globals are often
    // interrupted by the functions that serve them. `// unit: -` ends the
    // named region. The marker lines themselves are not emitted.
    let mut pending_name: Option<String> = None;
    // `//` comments and blank lines directly above a function belong to it: a
    // pruned function must not leave its explanation behind in the generated C
    // (ADR-50). A comment above code that is not a function is flushed back into
    // `pending`, and multi-line `/* */` blocks always stay there, so the file
    // header and section banners survive.
    let mut lead = String::new();
    let mut depth = 0i32;
    let mut state = CScan::Code;
    let mut in_function = false;
    for line in prefix.split_inclusive('\n') {
        let raw = line.strip_suffix('\n').unwrap_or(line);
        if !in_function {
            if let Some(name) = raw.trim_start().strip_prefix("// unit: ") {
                if !pending.is_empty() {
                    units.push((pending_name.take(), std::mem::take(&mut pending)));
                }
                let name = name.trim();
                pending_name = (name != "-").then(|| name.to_owned());
                continue;
            }
            if let Some((head, signature, name, tail)) = runtime_function_start(raw) {
                // A marker names a region that may span several physical
                // units (globals interrupted by functions): every pending
                // chunk inside the region carries the same name, so keeping
                // the name keeps the whole region.
                if !pending.is_empty() {
                    units.push((pending_name.clone(), std::mem::take(&mut pending)));
                }
                let mut text = std::mem::take(&mut lead);
                text.push_str(head); text.push_str(signature); text.push('{'); text.push_str(tail); text.push('\n');
                units.push((Some(name.to_owned()), text));
                let mut first = String::from("{");
                first.push_str(tail);
                state = CScan::Code;
                depth = c_brace_delta(&first, &mut state);
                in_function = depth > 0;
                continue;
            }
            let trimmed = raw.trim_start();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                lead.push_str(line);
            } else {
                if !lead.is_empty() { pending.push_str(&std::mem::take(&mut lead)); }
                pending.push_str(line);
            }
            continue;
        }
        units.last_mut().unwrap().1.push_str(line);
        depth += c_brace_delta(raw, &mut state);
        if depth <= 0 { depth = 0; in_function = false; state = CScan::Code; }
    }
    if !lead.is_empty() { pending.push_str(&lead); }
    if !pending.is_empty() { units.push((pending_name, pending)); }
    units
}

/// Every `ae_...` identifier in a piece of C text. Used both for roots and
/// for the transitive dependency walk; a symbol that names no function is
/// harmless (it is a type, macro or a name in a comment).
pub(in crate::frontend) fn ae_symbols(text: &str) -> Vec<String> {
    // `ae_` is three bytes: the prefix length and the slice width must agree
    // (the 2026-11-20 rename shortened the prefix, so both were retuned).
    const PREFIX: &str = "ae_";
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0usize;
    while i + PREFIX.len() <= bytes.len() {
        if &bytes[i..i + PREFIX.len()] == PREFIX.as_bytes() && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) {
            let mut end = i + PREFIX.len();
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') { end += 1; }
            found.push(text[i..end].to_owned());
            i = end;
            continue;
        }
        i += 1;
    }
    found
}

/// Marker on every runtime function whose Windows branch needs a declaration
/// from `<windows.h>`. The marker rides along with the function unit, so
/// pruning removes it exactly when the last such function is removed.
pub(in crate::frontend) const WIN32_HEADER_MARKER: &str = "/* win32-header */";
/// A function that calls Win32 entry points this runtime declares itself; it
/// needs no header, so it must not force <windows.h> into every program (ADR-55:
/// `print` is used by nearly every program, and the header costs about half a
/// second of build time).
#[cfg(test)]
pub(in crate::frontend) const WIN32_DECLARED_MARKER: &str = "/* win32-declared */";
pub(in crate::frontend) const WIN32_HEADER_INCLUDE: &str = "#include <windows.h>";
pub(in crate::frontend) const WIN32_HEADER_OMITTED: &str = "/* windows.h omitted */";

/// Keep only runtime functions reachable from the program. Roots are the
/// symbols in the program suffix plus every symbol in the always-retained
/// non-function text (macro bodies and static initialisers can call functions
/// that the generated code never names directly). The walk then follows calls
/// between retained functions. Dropping an unreachable function cannot change
/// behaviour: it has no caller in this translation unit.
pub(in crate::frontend) fn strip_define_lines(text: &str) -> String {
    // `#define` bodies in this runtime are numbers and type names, never
    // function calls, so they are not roots. The prelude result macros name
    // `ae_eN` types; a macro's *use* in a kept function forces that
    // layout through the AE_<NAME>_ scan below, not its definition line.
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if line.trim_start().starts_with("#define") { continue; }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The C macro prefix each preset result family answers to. The runtime uses
/// these names; their values (enum ids and tag constants) are generated from
/// the registered enums, never hardcoded (P2.4).
pub(in crate::frontend) const RESULT_FAMILY_PREFIXES: &[(&str, &str)] = &[
    ("ReadResult", "AE_READ_"), ("IntResult", "AE_INT_"), ("IntResult", "AE_WRITE_"),
    ("DirResult", "AE_DIR_"), ("FileResult", "AE_FILE_"), ("StatusResult", "AE_STATUS_"),
    ("BoolResult", "AE_BOOL_"), ("CommandResult", "AE_COMMAND_"), ("FloatResult", "AE_FLOAT_"),
    ("BytesResult", "AE_BYTES_"),
];

/// The generated `AE_<FAMILY>_RESULT`/`_OK`/`_ERR` defines the runtime source
/// names. Emitted between the prelude layouts and the runtime extension, so
/// the typedefs already exist and the functions that use the macros compile.
pub(in crate::frontend) fn runtime_result_aliases(enums: &[EnumDef]) -> String {
    let mut out = String::new();
    for (name, prefix) in RESULT_FAMILY_PREFIXES {
        let Some(eid) = enums.iter().position(|def| def.name == *name) else { continue };
        let _ = writeln!(out, "#define {prefix}RESULT ae_e{eid}");
        let _ = writeln!(out, "#define {prefix}OK AE_E{eid}_0");
        let _ = writeln!(out, "#define {prefix}ERR AE_E{eid}_1");
    }
    out
}

/// Which prelude enum an `AE_<NAME>_...` macro belongs to, resolved from the
/// registered enums. The layout of that enum must exist whenever a kept
/// function uses any of its macros.
pub(in crate::frontend) fn prelude_macro_prefixes(enums: &[EnumDef]) -> Vec<(&'static str, usize)> {
    RESULT_FAMILY_PREFIXES.iter().filter_map(|(name, prefix)| {
        enums.iter().position(|def| def.name == *name).map(|eid| (*prefix, eid))
    }).collect()
}

/// Keep only runtime functions reachable from the program. Roots are the
/// symbols in the program suffix plus every symbol in the always-retained
/// non-function text (static initialisers can call functions that the
/// generated code never names directly). The walk then follows calls between
/// retained functions. Prelude enum layouts are emitted on demand (ADR-66):
/// a layout exists when user code names the type, or when a kept function
/// uses one of the enum's `AE_<NAME>_` macros.
pub(in crate::frontend) fn prune_runtime(core: &str, ex: &str, prelude: &[(String, String, String)], prefixes: &[(&str, usize)], aliases: &str, suffix: &str) -> (String, usize) {
    let core_units = runtime_units(core);
    let ex_units = runtime_units(ex);
    // The layout release/forfeit functions are ordinary named units: they join
    // the reachability walk and are emitted (right after their typedef) only
    // when something calls them.
    let mut units: Vec<(Option<String>, &str)> = Vec::with_capacity(core_units.len() + prelude.len() * 2 + ex_units.len());
    for (name, body) in &core_units {
        units.push((name.clone(), body.as_str()));
    }
    for (eid, (_, release, forfeit)) in prelude.iter().enumerate() {
        units.push((Some(format!("ae_e{eid}_release")), release.as_str()));
        units.push((Some(format!("ae_e{eid}_forfeit")), forfeit.as_str()));
    }
    for (name, body) in &ex_units {
        units.push((name.clone(), body.as_str()));
    }

    let mut definitions: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, (name, _)) in units.iter().enumerate() {
        if let Some(name) = name { definitions.entry(name.clone()).or_default().push(index); }
    }
    let mut keep: HashSet<String> = HashSet::new();
    let mut queue: Vec<String> = Vec::new();
    queue.extend(ae_symbols(suffix));
    for (index, (name, body)) in units.iter().enumerate() {
        if name.is_none() {
            queue.extend(ae_symbols(&strip_define_lines(body)));
        }
        let _ = index;
    }
    // Hosts embedding the generated C may substitute the allocator without
    // the generated code naming it — but only programs that allocate can
    // meaningfully substitute, so the documented entry point joins the walk
    // only once an allocation user has survived it (charter rule 8, M3.1.01:
    // a program that never allocates carries none of the allocator).
    let drain = |queue: &mut Vec<String>, keep: &mut HashSet<String>| {
        while let Some(symbol) = queue.pop() {
            if !keep.insert(symbol.clone()) { continue; }
            if let Some(indices) = definitions.get(&symbol) {
                for &index in indices {
                    // A kept function that uses a prelude result macro needs that
                    // enum's typedef, even though the body only names the macro.
                    let body = units[index].1;
                    for (macro_prefix, eid) in prefixes {
                        if body.contains(macro_prefix) {
                            let typedef = format!("ae_e{eid}");
                            if !keep.contains(&typedef) { queue.push(typedef); }
                        }
                    }
                    for next in ae_symbols(body) {
                        if !keep.contains(&next) { queue.push(next); }
                    }
                }
            }
        }
    };
    drain(&mut queue, &mut keep);
    const ALLOCATOR_USERS: [&str; 5] = [
        "ae_alloc", "ae_alloc_resize", "ae_alloc_try", "ae_free", "ae_args",
    ];
    if ALLOCATOR_USERS.iter().any(|symbol| keep.contains(*symbol)) {
        queue.push("ae_set_allocator".to_owned());
        drain(&mut queue, &mut keep);
    }
    // A kept prelude layout's typedef piece may define payload-struct helpers
    // (ADR-0234). The piece is not a named function unit, so its own
    // dependencies (the string release/forfeit primitives, for instance) must
    // join the kept set explicitly; otherwise the helper calls an implicit,
    // pruned declaration.
    for (eid, (typedef, _, _)) in prelude.iter().enumerate() {
        if keep.contains(&format!("ae_e{eid}")) {
            for symbol in ae_symbols(typedef) {
                if !keep.contains(&symbol) { queue.push(symbol); }
            }
        }
    }
    drain(&mut queue, &mut keep);
    let mut out = String::new();
    for (name, body) in &core_units {
        if name.is_none() || name.as_ref().is_some_and(|n| keep.contains(n)) { out.push_str(body); }
    }
    for (eid, (typedef, release, forfeit)) in prelude.iter().enumerate() {
        if !keep.contains(&format!("ae_e{eid}")) { continue; }
        out.push_str(typedef);
        if keep.contains(&format!("ae_e{eid}_release")) { out.push_str(release); }
        if keep.contains(&format!("ae_e{eid}_forfeit")) { out.push_str(forfeit); }
    }
    // The generated result-family defines must precede the runtime extension
    // functions that name them. A program whose extension units were all
    // pruned carries none of the block (the runtime's fixed text never
    // references the macros once the static block moved here). The user
    // section may also name a family's tags directly (the binary reader's
    // try-form builds the enum in place), so the defines are unconditional:
    // a family the program never touches costs a handful of lines.
    out.push_str(aliases);
    for (name, body) in &ex_units {
        if name.is_none() || name.as_ref().is_some_and(|n| keep.contains(n)) { out.push_str(body); }
    }
    // The <windows.h> include lives in a non-function unit, so pruning alone
    // keeps it even when every Win32-dependent function was removed. Parsing
    // that header costs ~545 ms on Windows (measured), pure overhead for a
    // program that never calls the Win32 layer. Check the runtime part only:
    // user code is appended afterwards and must never influence this decision.
    // Failure mode is conservative: a missing marker only costs an unnecessary
    // header parse; a wrongly dropped header is a compile error, never a
    // silent behaviour change.
    if !out.contains(WIN32_HEADER_MARKER) {
        out = out.replacen(WIN32_HEADER_INCLUDE, WIN32_HEADER_OMITTED, 1);
    }
    let runtime_len = out.len();
    out.push_str(suffix);
    (out, runtime_len)
}
