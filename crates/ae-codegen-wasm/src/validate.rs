//! Zero-dependency WebAssembly 1.0 binary structural validator.

/// Structural summary of a validated WebAssembly 1.0 binary module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmSummary {
    pub type_count: usize,
    pub func_count: usize,
    pub has_memory: bool,
    pub global_count: usize,
    pub export_names: Vec<String>,
    pub data_segment_count: usize,
}

/// Validates the structural integrity of a WebAssembly 1.0 binary module.
pub fn validate_wasm_binary(bytes: &[u8]) -> Result<WasmSummary, String> {
    let mut reader = Reader::new(bytes);
    validate_header(&mut reader)?;

    let mut summary = WasmSummary {
        type_count: 0,
        func_count: 0,
        has_memory: false,
        global_count: 0,
        export_names: Vec::new(),
        data_segment_count: 0,
    };

    let mut last_section_id: u8 = 0;
    let mut code_count: Option<usize> = None;

    while !reader.is_empty() {
        let section_id = reader.read_byte("section id")?;
        let payload_len = reader.read_uleb128_u32("section payload length")?;
        let payload = reader.read_bytes(payload_len as usize, "section payload")?;

        if section_id == 0 {
            let mut sub = Reader::new(payload);
            let _custom_name = sub.read_name("custom section name")?;
            continue;
        }

        if section_id > 11 {
            return Err(format!("unknown section id {section_id}"));
        }
        if section_id <= last_section_id {
            return Err(format!(
                "section {section_id} is out of order or duplicated (previous section was {last_section_id})"
            ));
        }
        last_section_id = section_id;

        let mut sub = Reader::new(payload);
        match section_id {
            1 => summary.type_count = validate_type_section(&mut sub)?,
            3 => summary.func_count = validate_function_section(&mut sub, summary.type_count)?,
            5 => summary.has_memory = validate_memory_section(&mut sub)?,
            6 => summary.global_count = validate_global_section(&mut sub)?,
            7 => summary.export_names = validate_export_section(&mut sub, &summary)?,
            10 => {
                let count = validate_code_section(&mut sub, summary.func_count)?;
                code_count = Some(count);
            }
            11 => {
                summary.data_segment_count =
                    validate_data_section(&mut sub, summary.has_memory, summary.global_count)?;
            }
            other => {
                return Err(format!("unsupported section id {other}"));
            }
        }

        if !sub.is_empty() {
            return Err(format!(
                "section {section_id} has {} trailing byte(s)",
                sub.remaining()
            ));
        }
    }

    let resolved_code_count = code_count.unwrap_or(0);
    if summary.func_count != resolved_code_count {
        return Err(format!(
            "function section count ({}) does not match code section body count ({resolved_code_count})",
            summary.func_count
        ));
    }

    Ok(summary)
}

fn validate_header(reader: &mut Reader<'_>) -> Result<(), String> {
    if reader.remaining() < 8 {
        return Err(format!(
            "wasm binary too short for 8-byte header (got {} byte(s))",
            reader.remaining()
        ));
    }
    let magic = reader.read_bytes(4, "wasm magic")?;
    if magic != [0x00, 0x61, 0x73, 0x6D] {
        return Err(format!("invalid wasm magic header: {magic:02x?}"));
    }
    let version = reader.read_bytes(4, "wasm version")?;
    if version != [0x01, 0x00, 0x00, 0x00] {
        return Err(format!("unsupported wasm version: {version:02x?}"));
    }
    Ok(())
}

fn validate_type_section(sub: &mut Reader<'_>) -> Result<usize, String> {
    let count = sub.read_uleb128_u32("type count")? as usize;
    for idx in 0..count {
        let form = sub.read_byte("func type form")?;
        if form != 0x60 {
            return Err(format!("type {idx}: expected func form 0x60, got 0x{form:02x}"));
        }
        let param_count = sub.read_uleb128_u32("type param count")?;
        for _ in 0..param_count {
            sub.read_valtype("type param")?;
        }
        let result_count = sub.read_uleb128_u32("type result count")?;
        for _ in 0..result_count {
            sub.read_valtype("type result")?;
        }
    }
    Ok(count)
}

fn validate_function_section(sub: &mut Reader<'_>, type_count: usize) -> Result<usize, String> {
    let count = sub.read_uleb128_u32("function count")? as usize;
    for idx in 0..count {
        let type_idx = sub.read_uleb128_u32("function type index")? as usize;
        if type_idx >= type_count {
            return Err(format!(
                "function {idx} references out-of-bounds type index {type_idx} (type_count={type_count})"
            ));
        }
    }
    Ok(count)
}

fn validate_memory_section(sub: &mut Reader<'_>) -> Result<bool, String> {
    let count = sub.read_uleb128_u32("memory count")?;
    if count > 1 {
        return Err(format!("wasm 1.0 allows at most 1 memory, got {count}"));
    }
    for _ in 0..count {
        let flags = sub.read_byte("memory limits flags")?;
        let initial = sub.read_uleb128_u32("memory initial pages")?;
        match flags {
            0x00 => {}
            0x01 => {
                let max = sub.read_uleb128_u32("memory max pages")?;
                if initial > max {
                    return Err(format!(
                        "memory initial pages ({initial}) exceeds max pages ({max})"
                    ));
                }
            }
            other => {
                return Err(format!("invalid memory limits flag 0x{other:02x}"));
            }
        }
    }
    Ok(count > 0)
}

fn validate_global_section(sub: &mut Reader<'_>) -> Result<usize, String> {
    let count = sub.read_uleb128_u32("global count")? as usize;
    for idx in 0..count {
        sub.read_valtype("global value type")?;
        let mutability = sub.read_byte("global mutability")?;
        if mutability != 0x00 && mutability != 0x01 {
            return Err(format!(
                "global {idx}: invalid mutability byte 0x{mutability:02x}"
            ));
        }
        validate_const_expr(sub, idx, "global init", idx)?;
    }
    Ok(count)
}

fn validate_export_section(sub: &mut Reader<'_>, summary: &WasmSummary) -> Result<Vec<String>, String> {
    let count = sub.read_uleb128_u32("export count")? as usize;
    let mut names = Vec::with_capacity(count);
    for idx in 0..count {
        let name = sub.read_name("export name")?;
        let kind = sub.read_byte("export kind")?;
        let export_idx = sub.read_uleb128_u32("export index")? as usize;
        match kind {
            0x00 => {
                if export_idx >= summary.func_count {
                    return Err(format!(
                        "export `{name}` (#{idx}) references out-of-bounds function index {export_idx} (func_count={})",
                        summary.func_count
                    ));
                }
            }
            0x01 => {
                return Err(format!(
                    "export `{name}` (#{idx}) references out-of-bounds table index {export_idx} (table_count=0)"
                ));
            }
            0x02 => {
                let mem_count = usize::from(summary.has_memory);
                if export_idx >= mem_count {
                    return Err(format!(
                        "export `{name}` (#{idx}) references out-of-bounds memory index {export_idx} (mem_count={mem_count})"
                    ));
                }
            }
            0x03 => {
                if export_idx >= summary.global_count {
                    return Err(format!(
                        "export `{name}` (#{idx}) references out-of-bounds global index {export_idx} (global_count={})",
                        summary.global_count
                    ));
                }
            }
            other => {
                return Err(format!(
                    "export `{name}` (#{idx}) has invalid export kind 0x{other:02x}"
                ));
            }
        }
        names.push(name);
    }
    Ok(names)
}

fn validate_code_section(sub: &mut Reader<'_>, expected_func_count: usize) -> Result<usize, String> {
    let count = sub.read_uleb128_u32("code body count")? as usize;
    if count != expected_func_count {
        return Err(format!(
            "function section count ({expected_func_count}) does not match code section body count ({count})"
        ));
    }
    for idx in 0..count {
        let body_size = sub.read_uleb128_u32("code body size")? as usize;
        let body_bytes = sub.read_bytes(body_size, "code body")?;
        let mut body_reader = Reader::new(body_bytes);
        let local_runs = body_reader.read_uleb128_u32("local declaration count")?;
        for _ in 0..local_runs {
            let _local_count = body_reader.read_uleb128_u32("local run count")?;
            body_reader.read_valtype("local value type")?;
        }
        if body_reader.is_empty() {
            return Err(format!("code body {idx} has no instructions and is missing 0x0b end"));
        }
        if body_bytes.last().copied() != Some(0x0B) {
            return Err(format!("code body {idx} does not end with 0x0b"));
        }
    }
    Ok(count)
}

fn validate_data_section(
    sub: &mut Reader<'_>,
    has_memory: bool,
    global_count: usize,
) -> Result<usize, String> {
    let count = sub.read_uleb128_u32("data segment count")? as usize;
    for idx in 0..count {
        let mem_idx = sub.read_uleb128_u32("data segment memory index")?;
        if mem_idx != 0 {
            return Err(format!(
                "data segment {idx}: invalid memory index {mem_idx} (wasm 1.0 active segments must use memory 0)"
            ));
        }
        if !has_memory {
            return Err(format!(
                "data segment {idx} present without a memory section"
            ));
        }
        validate_const_expr(sub, idx, "data offset", global_count)?;
        let byte_len = sub.read_uleb128_u32("data segment byte length")? as usize;
        let _data = sub.read_bytes(byte_len, "data segment bytes")?;
    }
    Ok(count)
}

fn validate_const_expr(
    sub: &mut Reader<'_>,
    item_idx: usize,
    context: &str,
    global_count: usize,
) -> Result<(), String> {
    let opcode = sub.read_byte(context)?;
    match opcode {
        0x41 => {
            let _ = sub.read_sleb128_i32(context)?;
        }
        0x42 => {
            let _ = sub.read_sleb128_i64(context)?;
        }
        0x43 => {
            let _ = sub.read_bytes(4, context)?;
        }
        0x44 => {
            let _ = sub.read_bytes(8, context)?;
        }
        0x23 => {
            let global_idx = sub.read_uleb128_u32(context)? as usize;
            if global_idx >= global_count {
                return Err(format!(
                    "{context} #{item_idx}: global.get index {global_idx} out of bounds (global_count={global_count})"
                ));
            }
        }
        other => {
            return Err(format!(
                "{context} #{item_idx}: unsupported constant expression opcode 0x{other:02x}"
            ));
        }
    }
    let end = sub.read_byte("constant expression end")?;
    if end != 0x0B {
        return Err(format!(
            "{context} #{item_idx}: expected 0x0b end after constant expression, got 0x{end:02x}"
        ));
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    const fn is_empty(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn read_byte(&mut self, what: &str) -> Result<u8, String> {
        let byte = *self.bytes.get(self.pos).ok_or_else(|| {
            format!("unexpected end of input while reading {what} at offset {}", self.pos)
        })?;
        self.pos += 1;
        Ok(byte)
    }

    fn read_bytes(&mut self, len: usize, what: &str) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(len).ok_or_else(|| {
            format!("length overflow while reading {what} at offset {}", self.pos)
        })?;
        if end > self.bytes.len() {
            return Err(format!(
                "truncated {what} at offset {}: needed {len} byte(s), only {} remaining",
                self.pos,
                self.remaining()
            ));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_uleb128_u32(&mut self, what: &str) -> Result<u32, String> {
        let start = self.pos;
        let mut result = 0u64;
        let mut shift = 0u32;
        for step in 0..5 {
            let byte = *self.bytes.get(self.pos).ok_or_else(|| {
                format!("truncated ULEB128 while reading {what} at offset {start}")
            })?;
            self.pos += 1;
            if step == 4 && (byte & 0xF0) != 0 {
                return Err(format!(
                    "ULEB128 u32 overflow while reading {what} at offset {start}"
                ));
            }
            result |= u64::from(byte & 0x7F) << shift;
            if (byte & 0x80) == 0 {
                return u32::try_from(result).map_err(|_| {
                    format!("ULEB128 u32 overflow while reading {what} at offset {start}")
                });
            }
            shift += 7;
        }
        Err(format!(
            "overlong ULEB128 while reading {what} at offset {start}"
        ))
    }

    fn read_sleb128_i32(&mut self, what: &str) -> Result<i32, String> {
        let start = self.pos;
        let mut result = 0i64;
        let mut shift = 0u32;
        for step in 0..5 {
            let byte = *self.bytes.get(self.pos).ok_or_else(|| {
                format!("truncated SLEB128 while reading {what} at offset {start}")
            })?;
            self.pos += 1;
            result |= i64::from(byte & 0x7F) << shift;
            shift += 7;
            if (byte & 0x80) == 0 {
                if step == 4 {
                    let sign_ok = (byte & 0x40) == 0 && (byte & 0x78) == 0
                        || (byte & 0x40) != 0 && (byte & 0x78) == 0x78;
                    if !sign_ok {
                        return Err(format!(
                            "SLEB128 i32 overflow while reading {what} at offset {start}"
                        ));
                    }
                }
                if shift < 64 && (byte & 0x40) != 0 {
                    result |= !0i64 << shift;
                }
                return i32::try_from(result).map_err(|_| {
                    format!("SLEB128 i32 overflow while reading {what} at offset {start}")
                });
            }
        }
        Err(format!(
            "overlong SLEB128 while reading {what} at offset {start}"
        ))
    }

    fn read_sleb128_i64(&mut self, what: &str) -> Result<i64, String> {
        let start = self.pos;
        let mut result = 0i64;
        let mut shift = 0u32;
        for step in 0..10 {
            let byte = *self.bytes.get(self.pos).ok_or_else(|| {
                format!("truncated SLEB128 while reading {what} at offset {start}")
            })?;
            self.pos += 1;
            if step == 9 && (byte & 0x80) != 0 {
                return Err(format!(
                    "overlong SLEB128 i64 while reading {what} at offset {start}"
                ));
            }
            result |= i64::from(byte & 0x7F) << shift;
            shift += 7;
            if (byte & 0x80) == 0 {
                if shift < 64 && (byte & 0x40) != 0 {
                    result |= !0i64 << shift;
                }
                return Ok(result);
            }
        }
        Err(format!(
            "overlong SLEB128 i64 while reading {what} at offset {start}"
        ))
    }

    fn read_valtype(&mut self, what: &str) -> Result<u8, String> {
        let byte = self.read_byte(what)?;
        match byte {
            0x7C..=0x7F => Ok(byte),
            other => Err(format!("invalid value type 0x{other:02x} for {what}")),
        }
    }

    fn read_name(&mut self, what: &str) -> Result<String, String> {
        let len = self.read_uleb128_u32(what)? as usize;
        let bytes = self.read_bytes(len, what)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|err| format!("invalid UTF-8 in {what}: {err}"))
    }
}
