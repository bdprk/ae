//! C11 runtime unit splitting and reachability pruning.
//!
//! Splits the static C11 runtime (base, core, and generated integer helpers)
//! into top-level units and retains only those transitively reachable from the
//! emitted program.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CScan {
    Code,
    Str,
    Char,
    Block,
}

fn c_brace_delta(line: &str, state: &mut CScan) -> i32 {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut delta = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        match *state {
            CScan::Block => {
                if b == b'*' && next == b'/' {
                    *state = CScan::Code;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            CScan::Str => {
                if b == b'\\' {
                    i += 2;
                } else {
                    if b == b'"' {
                        *state = CScan::Code;
                    }
                    i += 1;
                }
            }
            CScan::Char => {
                if b == b'\\' {
                    i += 2;
                } else {
                    if b == b'\'' {
                        *state = CScan::Code;
                    }
                    i += 1;
                }
            }
            CScan::Code => {
                if b == b'/' && next == b'*' {
                    *state = CScan::Block;
                    i += 2;
                } else if b == b'/' && next == b'/' {
                    break;
                } else if b == b'"' {
                    *state = CScan::Str;
                    i += 1;
                } else if b == b'\'' {
                    *state = CScan::Char;
                    i += 1;
                } else {
                    if b == b'{' {
                        delta += 1;
                    } else if b == b'}' {
                        delta -= 1;
                    }
                    i += 1;
                }
            }
        }
    }
    delta
}

/// Recognise single-line `static ... ae_xxx(<args>) {` function definitions
/// (including `_Noreturn` before or after `static`).
fn runtime_function_start(line: &str) -> Option<&str> {
    let at = line.find("static ")?;
    let head = line[..at].trim();
    if !head.is_empty() && head != "_Noreturn" {
        return None;
    }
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
    if !rest[close + 1..brace].trim().is_empty() {
        return None;
    }
    let prefix = &rest[..open];
    let name = &prefix[prefix.rfind("ae_")?..];
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    Some(name)
}

/// Split runtime C source into top-level units.
///
/// Each unit carries a list of trigger symbol names; an empty list means the
/// unit is always retained (headers, core typedefs, etc.).
fn runtime_units(src: &str) -> Vec<(Vec<String>, String)> {
    let mut units: Vec<(Vec<String>, String)> = Vec::new();
    let mut pending = String::new();
    let mut pending_names: Vec<String> = Vec::new();
    let mut lead = String::new();
    let mut depth = 0i32;
    let mut state = CScan::Code;
    let mut in_function = false;

    for line in src.split_inclusive('\n') {
        let raw = line.strip_suffix('\n').unwrap_or(line);
        let raw_trimmed = raw.trim_start();
        if !in_function {
            if let Some(spec) = raw_trimmed.strip_prefix("// unit: ") {
                if !lead.is_empty() {
                    pending.push_str(&std::mem::take(&mut lead));
                }
                if !pending.is_empty() {
                    units.push((std::mem::take(&mut pending_names), std::mem::take(&mut pending)));
                }
                let spec = spec.trim();
                pending_names = if spec == "-" {
                    Vec::new()
                } else {
                    spec.split_whitespace().map(str::to_owned).collect()
                };
                continue;
            }
            if pending_names.is_empty()
                && let Some(name) = runtime_function_start(raw)
            {
                if !pending.is_empty() {
                    units.push((Vec::new(), std::mem::take(&mut pending)));
                }
                let mut text = std::mem::take(&mut lead);
                text.push_str(line);
                units.push((vec![name.to_owned()], text));
                let open_at = raw.find('{').unwrap_or(raw.len());
                state = CScan::Code;
                depth = c_brace_delta(&raw[open_at..], &mut state);
                in_function = depth > 0;
                continue;
            }
            if raw_trimmed.is_empty() || raw_trimmed.starts_with("//") {
                lead.push_str(line);
            } else {
                if !lead.is_empty() {
                    pending.push_str(&std::mem::take(&mut lead));
                }
                pending.push_str(line);
            }
            continue;
        }
        units.last_mut().expect("in_function implies unit").1.push_str(line);
        depth += c_brace_delta(raw, &mut state);
        if depth <= 0 {
            depth = 0;
            in_function = false;
            state = CScan::Code;
        }
    }
    if !lead.is_empty() {
        pending.push_str(&lead);
    }
    if !pending.is_empty() {
        units.push((pending_names, pending));
    }
    units
}

/// Extract every `ae_*` identifier from C source text.
pub(crate) fn ae_symbols(text: &str) -> Vec<String> {
    const PREFIX: &[u8] = b"ae_";
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0usize;
    while i + PREFIX.len() <= bytes.len() {
        if &bytes[i..i + PREFIX.len()] == PREFIX
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let mut end = i + PREFIX.len();
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            found.push(text[i..end].to_owned());
            i = end;
            continue;
        }
        i += 1;
    }
    found
}

struct IndexedUnit {
    body: String,
    dependencies: Vec<String>,
}

/// Pre-indexed C11 runtime units for O(reachable) pruning without re-parsing
/// the static 200+ KB runtime on every compilation.
pub(crate) struct RuntimeIndex {
    // Source order is emission order. Several units can provide the same
    // symbol, and a named region can be reached through any of its aliases.
    units: Vec<IndexedUnit>,
    definitions: HashMap<String, Vec<usize>>,
    always_kept: Vec<usize>,
}

impl RuntimeIndex {
    pub(crate) fn build(runtime_src: &str) -> Self {
        let units = runtime_units(runtime_src);
        let mut definitions: HashMap<String, Vec<usize>> = HashMap::new();
        let mut indexed = Vec::with_capacity(units.len());
        let mut always_kept = Vec::new();

        for (idx, (names, body)) in units.into_iter().enumerate() {
            if names.is_empty() {
                always_kept.push(idx);
            } else {
                for name in names {
                    definitions.entry(name).or_default().push(idx);
                }
            }
            indexed.push(IndexedUnit {
                dependencies: ae_symbols(&body),
                body,
            });
        }

        Self {
            units: indexed,
            definitions,
            always_kept,
        }
    }

    /// Retain only runtime units transitively reachable from the program or preamble roots.
    pub(crate) fn prune(&self, program: &str, roots: &[&str]) -> String {
        let mut kept_units = vec![false; self.units.len()];
        let mut visited: HashSet<&str> = HashSet::new();
        let program_syms = ae_symbols(program);
        let mut queue: Vec<&str> = Vec::with_capacity(program_syms.len() + 16);
        for sym in &program_syms {
            queue.push(sym.as_str());
        }
        queue.extend(roots.iter().copied());

        for &idx in &self.always_kept {
            kept_units[idx] = true;
            for dep in &self.units[idx].dependencies {
                queue.push(dep.as_str());
            }
        }

        while let Some(sym) = queue.pop() {
            if !visited.insert(sym) {
                continue;
            }
            if let Some(indices) = self.definitions.get(sym) {
                for &idx in indices {
                    if kept_units[idx] {
                        continue;
                    }
                    kept_units[idx] = true;
                    for next in &self.units[idx].dependencies {
                        if !visited.contains(next.as_str()) {
                            queue.push(next.as_str());
                        }
                    }
                }
            }
        }

        let total_len: usize = self
            .units
            .iter()
            .enumerate()
            .filter(|(i, _)| kept_units[*i])
            .map(|(_, unit)| unit.body.len())
            .sum();
        let mut out = String::with_capacity(total_len);
        for (idx, unit) in self.units.iter().enumerate() {
            if kept_units[idx] {
                out.push_str(&unit.body);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::RuntimeIndex;

    #[test]
    fn aliases_retain_all_providers_once_in_source_order() {
        let index = RuntimeIndex::build(concat!(
            "// unit: ae_pair ae_alias\n",
            "typedef int ae_pair;\n",
            "// unit: ae_unused\n",
            "typedef int ae_unused;\n",
            "// unit: ae_pair\n",
            "static ae_pair value;\n",
        ));
        let expected = "typedef int ae_pair;\nstatic ae_pair value;\n";
        assert_eq!(index.prune("ae_alias", &[]), expected);
        assert_eq!(index.prune("ae_pair ae_alias", &[]), expected);
        assert_eq!(index.prune("ae_pair_extra", &[]), "");
    }

    #[test]
    fn fixed_text_and_preamble_roots_seed_reachability() {
        let fixed = "#define START ae_start\n";
        let start = "static void ae_start(void) { ae_leaf(); }\n";
        let leaf = "static void ae_leaf(void) {}\n";
        let sink = "static void ae_fail_at(void) {}\n";
        let index = RuntimeIndex::build(&[fixed, start, leaf, sink].concat());
        assert_eq!(index.prune("", &[]), [fixed, start, leaf].concat());
        assert_eq!(
            index.prune("", &["ae_fail_at"]),
            [fixed, start, leaf, sink].concat()
        );
    }
}
