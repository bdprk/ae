//! `ae bindgen`: a C header subset to AE declarations (M7.1.01/M7.1.02).
//!
//! The accepted subset is deliberately small and precise:
//! - `struct Name { <field>; ... };` with scalar or pointer fields;
//! - `typedef <type> Name;` scalar aliases;
//! - `<type> name(<type> arg, ...);` function prototypes (emitted as
//!   `extern "C" fn` declarations).
//!
//! Unsupported declarations fail with a precise diagnostic instead of a
//! guess: bitfields name the field and its width, arrays/function pointers
//! name the field, unions/enums name the declaration, and platform-dependent
//! types (`long`, `size_t`) ask for a fixed-width spelling.

use std::fmt::Write as _;

/// One parsed struct field.
#[derive(Debug)]
// The layout facts are the emitted source's contract: tests compare them
// with a compiled C probe.
#[allow(dead_code)]
pub struct CField {
    pub name: String,
    pub ty: &'static str,
    /// Byte offset computed by the C layout rules (natural alignment).
    pub offset: usize,
}

/// One parsed struct.
#[derive(Debug)]
#[allow(dead_code)]
pub struct CStruct {
    pub name: String,
    pub fields: Vec<CField>,
    pub size: usize,
    pub align: usize,
}

/// A generated binding: the AE source plus the structs it declares.
#[derive(Debug)]
#[allow(dead_code)]
pub struct Bindings {
    pub source: String,
    pub structs: Vec<CStruct>,
}

/// Map a C type spelling to its AE spelling and (size, align).
fn map_type(spelling: &str) -> Result<(&'static str, usize, usize), String> {
    let trimmed = spelling.trim();
    // Collapse internal whitespace (`unsigned  int`).
    let normalized = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(match normalized.as_str() {
        "int8_t" | "signed char" | "char" => ("i8", 1, 1),
        "uint8_t" | "unsigned char" => ("u8", 1, 1),
        "int16_t" | "short" | "short int" | "signed short" => ("i16", 2, 2),
        "uint16_t" | "unsigned short" | "unsigned short int" => ("u16", 2, 2),
        "int32_t" | "int" | "signed int" => ("i32", 4, 4),
        "uint32_t" | "unsigned" | "unsigned int" => ("u32", 4, 4),
        "int64_t" | "long long" | "long long int" | "signed long long" => ("i64", 8, 8),
        "uint64_t" | "unsigned long long" | "unsigned long long int" => ("u64", 8, 8),
        "float" => ("f32", 4, 4),
        "double" => ("f64", 8, 8),
        "bool" | "_Bool" => ("bool", 1, 1),
        other => {
            if other.ends_with('*') {
                // Every object pointer has the target's pointer size and
                // alignment; AE spells the pointee type, so bind the pointer
                // as an opaque `*mut i64` and let the caller retag it.
                return Ok(("*mut i64", 8, 8));
            }
            return Err(format!(
                "unsupported C type '{other}'; supported: fixed-width integers, int/unsigned, float, double, bool, pointers"
            ));
        }
    })
}

/// Split a parameter list on commas that are not inside parentheses.
fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

/// Map a C function-pointer parameter (`int64_t (*cb)(int64_t)`) to an AE
/// `fn(..) -> ret` spelling. Returns `None` for a non-pointer parameter.
fn map_function_pointer(spelling: &str) -> Option<Result<String, String>> {
    let trimmed = spelling.trim();
    let pointer_at = trimmed.find("(*")?;
    let ret = trimmed[..pointer_at].trim();
    let close = trimmed[pointer_at..].find(')')? + pointer_at;
    let inner = trimmed[close + 1..].trim();
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?;
    Some((|| {
        let (ret_ty, _, _) = map_type(ret)?;
        let mut params = Vec::new();
        for (index, arg) in split_top_level_commas(inner).into_iter().enumerate() {
            let mut words = arg.split_whitespace().collect::<Vec<_>>();
            if words.len() >= 2 { words.pop(); }
            let (arg_ty, _, _) = map_type(&words.join(" "))?;
            let _ = index;
            params.push(arg_ty);
        }
        Ok(format!("fn({}) -> {ret_ty}", params.join(", ")))
    })())
}

fn align_up(value: usize, align: usize) -> usize {
    value.div_ceil(align) * align
}

/// Strip `//` and `/* */` comments.
fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'/' && at + 1 < bytes.len() && bytes[at + 1] == b'/' {
            while at < bytes.len() && bytes[at] != b'\n' { at += 1; }
        } else if bytes[at] == b'/' && at + 1 < bytes.len() && bytes[at + 1] == b'*' {
            at += 2;
            while at + 1 < bytes.len() && !(bytes[at] == b'*' && bytes[at + 1] == b'/') { at += 1; }
            at = (at + 2).min(bytes.len());
        } else {
            out.push(bytes[at] as char);
            at += 1;
        }
    }
    out
}

/// Parse the supported header subset into AE declarations.
pub fn parse_header(header: &str, text: &str) -> Result<Bindings, String> {
    let cleaned = strip_comments(text);
    // Split top-level declarations on ';' while keeping braced bodies whole.
    let mut declarations: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in cleaned.chars() {
        match ch {
            '{' => { depth += 1; current.push(ch); }
            '}' => { depth -= 1; current.push(ch); }
            ';' if depth == 0 => {
                let trimmed = current.trim().to_owned();
                if !trimmed.is_empty() { declarations.push(trimmed); }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let trailing = current.trim();
    if !trailing.is_empty() {
        // A trailing declaration without ';' is a malformed header, except a
        // struct body whose closing ';' the caller may have omitted.
        return Err(format!("declaration is missing its ';': '{trailing}'"));
    }

    let mut structs: Vec<CStruct> = Vec::new();
    let mut aliases: Vec<(String, &'static str)> = Vec::new();
    let mut prototypes: Vec<String> = Vec::new();

    for declaration in &declarations {
        let text = declaration.trim();
        // struct Name { ... }
        if let Some(rest) = text.strip_prefix("struct ") {
            let Some(open) = rest.find('{') else {
                return Err(format!("struct declaration without a body: '{text}'"));
            };
            let name = rest[..open].trim().to_owned();
            if name.is_empty() { return Err(format!("struct declaration without a name: '{text}'")); }
            let Some(close) = rest.rfind('}') else {
                return Err(format!("struct '{name}' is missing its closing '}}'"));
            };
            let body = &rest[open + 1..close];
            let mut fields: Vec<CField> = Vec::new();
            let mut offset = 0usize;
            let mut align = 1usize;
            for field_text in body.split(';') {
                let field_text = field_text.trim();
                if field_text.is_empty() { continue; }
                if field_text.contains(':') {
                    let field_name = field_text
                        .split(':')
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .last()
                        .unwrap_or("<unnamed>");
                    let width = field_text.split(':').nth(1).unwrap_or("?").trim();
                    return Err(format!(
                        "unsupported bitfield '{field_name}' in struct '{name}' (width {width}); bitfields have no AE layout spelling"
                    ));
                }
                if field_text.contains('[') {
                    return Err(format!(
                        "unsupported array field in struct '{name}': '{field_text}'; bind the elements individually"
                    ));
                }
                if field_text.contains('(') {
                    return Err(format!(
                        "unsupported function-pointer field in struct '{name}': '{field_text}'"
                    ));
                }
                let mut parts = field_text.rsplitn(2, char::is_whitespace);
                let field_name = parts.next().unwrap_or("").trim().to_owned();
                let type_spelling = parts.next().unwrap_or("").trim().to_owned();
                if field_name.is_empty() || type_spelling.is_empty() {
                    return Err(format!("malformed field in struct '{name}': '{field_text}'"));
                }
                let (ae_ty, size, field_align) = map_type(&type_spelling)?;
                offset = align_up(offset, field_align);
                fields.push(CField { name: field_name, ty: ae_ty, offset });
                offset += size;
                align = align.max(field_align);
            }
            let size = align_up(offset, align);
            structs.push(CStruct { name, fields, size, align });
            continue;
        }
        if let Some(rest) = text.strip_prefix("typedef ") {
            let mut parts = rest.split_whitespace().collect::<Vec<_>>();
            if parts.len() < 2 {
                return Err(format!("malformed typedef: '{text}'"));
            }
            let alias = parts.pop().unwrap().to_owned();
            let base = parts.join(" ");
            let (ae_ty, _, _) = map_type(&base)?;
            aliases.push((alias, ae_ty));
            continue;
        }
        if text.starts_with("enum ") || text.starts_with("union ") {
            let kind = text.split_whitespace().next().unwrap_or("declaration");
            return Err(format!("unsupported {kind} declaration: '{text}'; structs, typedefs and function prototypes are supported"));
        }
        // A function prototype: `ret name(args)`.
        if let Some(open) = text.find('(') {
            let Some(close) = text.rfind(')') else {
                return Err(format!("malformed function prototype: '{text}'"));
            };
            let before = text[..open].trim();
            let args = text[open + 1..close].trim();
            let mut parts = before.rsplitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("").trim();
            let ret = parts.next().unwrap_or("").trim();
            if name.is_empty() || ret.is_empty() {
                return Err(format!("malformed function prototype: '{text}'"));
            }
            let (ret_ty, _, _) = map_type(ret)?;
            let mut params = Vec::new();
            for arg in split_top_level_commas(args) {
                if let Some(mapped) = map_function_pointer(arg) {
                    params.push(mapped?);
                    continue;
                }
                // Drop a trailing parameter name: `int64_t a` -> `int64_t`.
                let mut words = arg.split_whitespace().collect::<Vec<_>>();
                if words.len() >= 2 { words.pop(); }
                let (arg_ty, _, _) = map_type(&words.join(" "))?;
                params.push(arg_ty.to_owned());
            }
            let named = params
                .iter()
                .enumerate()
                .map(|(index, ty)| format!("a{index}: {ty}"))
                .collect::<Vec<_>>()
                .join(", ");
            prototypes.push(format!("extern \"C\" fn {name}({named}) -> {ret_ty};"));
            continue;
        }
        return Err(format!("unsupported declaration: '{text}'"));
    }

    // Emit AE source.
    let mut source = String::new();
    let _ = writeln!(source, "// Generated by `ae bindgen` from {header}.");
    let _ = writeln!(source, "// Layout facts below are the C layout rules (natural alignment).");
    for (alias, ty) in &aliases {
        let _ = writeln!(source, "pub fn {alias}_of(v: {ty}) -> {ty} {{ return v; }}");
    }
    for st in &structs {
        let _ = writeln!(source);
        let _ = writeln!(source, "#[repr(C)]");
        let _ = writeln!(source, "pub struct {} {{", st.name);
        for field in &st.fields {
            let _ = writeln!(source, "    {}: {},", field.name, field.ty);
        }
        let _ = writeln!(source, "}}");
        let _ = writeln!(source);
        let _ = writeln!(source, "pub fn {}_size() -> i64 {{ return c_size_of[{}](); }}", st.name, st.name);
        for field in &st.fields {
            let _ = writeln!(
                source,
                "pub fn {}_offset_{}() -> i64 {{ return c_offset_of[{}](\"{}\"); }}",
                st.name, field.name, st.name, field.name
            );
        }
    }
    for prototype in &prototypes {
        let _ = writeln!(source);
        let _ = writeln!(source, "{prototype}");
    }
    Ok(Bindings { source, structs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scalar_structs_with_c_layout() {
        let header = "struct Mixed { bool flag; int64_t val; double rate; };";
        let bindings = parse_header("mixed.h", header).unwrap();
        let mixed = &bindings.structs[0];
        assert_eq!(mixed.name, "Mixed");
        assert_eq!(mixed.size, 24);
        assert_eq!(mixed.align, 8);
        assert_eq!(mixed.fields[0].offset, 0);
        assert_eq!(mixed.fields[1].offset, 8);
        assert_eq!(mixed.fields[2].offset, 16);
        assert!(bindings.source.contains("pub struct Mixed {"));
        assert!(bindings.source.contains("pub fn Mixed_offset_val() -> i64"));
    }

    #[test]
    fn bitfields_fail_with_the_field_and_width() {
        let error = parse_header("bits.h", "struct Bits { unsigned a : 3; };").unwrap_err();
        assert!(error.contains("bitfield 'a'"), "{error}");
        assert!(error.contains("width 3"), "{error}");
    }

    #[test]
    fn platform_dependent_types_are_rejected() {
        let error = parse_header("long.h", "struct L { long value; };").unwrap_err();
        assert!(error.contains("unsupported C type 'long'"), "{error}");
    }

    #[test]
    fn prototypes_map_function_pointer_parameters() {
        let bindings = parse_header("cb.h", "int64_t apply(int64_t (*cb)(int64_t), int64_t value);").unwrap();
        assert!(bindings.source.contains("extern \"C\" fn apply(a0: fn(i64) -> i64, a1: i64) -> i64;"), "{}", bindings.source);
    }

    #[test]
    fn prototypes_become_extern_c_declarations() {
        let bindings = parse_header("p.h", "int64_t probe_add(int64_t a, int64_t b);").unwrap();
        assert!(bindings.source.contains("extern \"C\" fn probe_add(a0: i64, a1: i64) -> i64;"));
    }
}
