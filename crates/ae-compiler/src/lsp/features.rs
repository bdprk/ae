use super::{describe_spelling, LspServer, Position, Range};

impl LspServer {
    /// R3d: selection ranges — innermost to outermost: the identifier under
    /// the cursor, its line, the enclosing brace block, then the whole file.
    pub(super) fn selection_ranges(&self, uri: &str, positions: &[Position]) -> Vec<Vec<Range>> {
        let Some(doc) = self.documents.get(uri) else {
            return positions.iter().map(|_| Vec::new()).collect();
        };
        let bytes = doc.text.as_bytes();
        positions
            .iter()
            .map(|&pos| {
                let offset = doc.line_index.position_to_offset(&doc.text, pos);
                let mut chain = Vec::new();
                // 1. The identifier under the cursor.
                let mut start = offset.min(bytes.len());
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                {
                    start -= 1;
                }
                let mut end = offset.min(bytes.len());
                while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                chain.push(Range {
                    start: doc.line_index.offset_to_position(&doc.text, start),
                    end: doc.line_index.offset_to_position(&doc.text, end),
                });
                // 2. The line.
                let line_start = doc.text[..offset.min(bytes.len())]
                    .rfind('\n')
                    .map_or(0, |index| index + 1);
                let line_end = doc.text[offset.min(bytes.len())..]
                    .find('\n')
                    .map_or(bytes.len(), |index| offset.min(bytes.len()) + index);
                chain.push(Range {
                    start: doc.line_index.offset_to_position(&doc.text, line_start),
                    end: doc.line_index.offset_to_position(&doc.text, line_end),
                });
                // 3. The enclosing brace block, walking outwards.
                let mut depth = 0usize;
                let mut open = None;
                let mut index = offset.min(bytes.len());
                while index > 0 {
                    index -= 1;
                    match bytes[index] {
                        b'}' => depth += 1,
                        b'{' => {
                            if depth == 0 {
                                open = Some(index);
                                break;
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                }
                if let Some(open) = open {
                    let mut depth = 0usize;
                    let mut index = open;
                    let mut close = None;
                    while index < bytes.len() {
                        match bytes[index] {
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    close = Some(index + 1);
                                    break;
                                }
                            }
                            _ => {}
                        }
                        index += 1;
                    }
                    if let Some(close) = close {
                        chain.push(Range {
                            start: doc.line_index.offset_to_position(&doc.text, open),
                            end: doc.line_index.offset_to_position(&doc.text, close),
                        });
                    }
                }
                // 4. The whole file.
                chain.push(Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: doc.line_index.offset_to_position(&doc.text, bytes.len()),
                });
                chain
            })
            .collect()
    }

    /// R3d: semantic tokens — each resolved occurrence becomes a token whose
    /// type follows the def it names (variable/parameter/function/struct/
    /// enum/property for a field read). The LSP wire form is the delta-encoded
    /// quintuple array: [deltaLine, deltaStartChar, length, tokenType, mods].
    pub(super) fn semantic_tokens(&self, uri: &str) -> Vec<u32> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(cached) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &cached.2;
        let mut located: Vec<(u32, u32, u32, u32)> = Vec::new();
        for function in &resolution.functions {
            for occurrence in &function.occurrences {
                let Some(target) = occurrence.target else {
                    continue;
                };
                let Some(def) = resolution.defs.get(target.0 as usize) else {
                    continue;
                };
                if def.imported && def.kind == ae_resolve::DefKind::Variant {
                    continue;
                }
                let token_type = match def.kind {
                    ae_resolve::DefKind::Function => 2,
                    ae_resolve::DefKind::Struct => 3,
                    ae_resolve::DefKind::Enum => 4,
                    ae_resolve::DefKind::Parameter | ae_resolve::DefKind::ClosureParameter => 1,
                    ae_resolve::DefKind::Binding
                    | ae_resolve::DefKind::ForBinding
                    | ae_resolve::DefKind::PatternBinding => 0,
                    _ => continue,
                };
                let start = doc
                    .line_index
                    .offset_to_position(&doc.text, occurrence.range.start);
                let end = doc
                    .line_index
                    .offset_to_position(&doc.text, occurrence.range.end);
                if start.line != end.line {
                    continue;
                }
                located.push((
                    start.line,
                    start.character,
                    end.character.saturating_sub(start.character),
                    token_type,
                ));
            }
        }
        located.sort_unstable();
        located.dedup();
        let mut data = Vec::with_capacity(located.len() * 5);
        let mut previous_line = 0u32;
        let mut previous_character = 0u32;
        for (line, character, length, token_type) in located {
            let delta_line = line - previous_line;
            let delta_start = if delta_line == 0 {
                character.saturating_sub(previous_character)
            } else {
                character
            };
            data.extend([delta_line, delta_start, length, token_type, 0]);
            previous_line = line;
            previous_character = character;
        }
        data
    }

    /// R3d: inlay hints — every file-local binding with a resolved type gets
    /// a `: type` hint right after its name, so the editor shows the inferred
    /// shape the def table carries. Deferred shapes stay silent.
    pub(super) fn inlay_hints(&self, uri: &str) -> Vec<(Position, String)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(cached) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &cached.2;
        resolution
            .defs
            .iter()
            .filter(|def| !def.imported && def.kind == ae_resolve::DefKind::Binding)
            .filter_map(|def| {
                let shape = def.inferred.as_ref()?;
                let label = format!(": {}", describe_spelling(shape, resolution));
                Some((
                    doc.line_index.offset_to_position(&doc.text, def.range.end),
                    label,
                ))
            })
            .collect()
    }

    /// R3d: folding ranges — a brace-balanced brace pair folds from its line
    /// to the line of its closing brace; a run of `//` comment lines folds as
    /// one comment region. Purely lexical, no resolution needed.
    pub(super) fn folding_ranges(&self, uri: &str) -> Vec<(u32, u32, &'static str)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        let mut line_start = 0usize;
        let mut line = 0u32;
        let mut open: Vec<u32> = Vec::new();
        let mut comment_block: Option<u32> = None;
        let mut in_block_comment = false;
        let bytes = doc.text.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            match bytes[index] {
                b'\n' => {
                    let text = &doc.text[line_start..index];
                    let trimmed = text.trim_start().starts_with("//");
                    match (trimmed, comment_block) {
                        (true, None) => comment_block = Some(line),
                        (false, Some(start)) => {
                            let end = line.saturating_sub(1);
                            if end > start {
                                ranges.push((start, end, "comment"));
                            }
                            comment_block = None;
                        }
                        _ => {}
                    }
                    line += 1;
                    line_start = index + 1;
                }
                b'{' if !in_block_comment => open.push(line),
                b'}' if !in_block_comment => {
                    if let Some(start) = open.pop()
                        && line > start
                    {
                        ranges.push((start, line, ""));
                    }
                }
                b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'*' => {
                    in_block_comment = true;
                    index += 1;
                }
                b'*' if in_block_comment
                    && index + 1 < bytes.len()
                    && bytes[index + 1] == b'/' =>
                {
                    in_block_comment = false;
                    index += 1;
                }
                _ => {}
            }
            index += 1;
        }
        if let Some(start) = comment_block {
            let end = line.saturating_sub(1);
            if end > start {
                ranges.push((start, end, "comment"));
            }
        }
        ranges
    }
}
