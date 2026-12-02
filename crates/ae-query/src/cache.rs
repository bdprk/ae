//! Atomic on-disk cache serialization and corruption-recovering persistence.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use crate::db::{MemoEntry, QueryDb, SourceEntry};
use crate::fingerprint::Fingerprint;
use crate::types::{CheckSummary, FileId, QueryError, QueryKey, QueryKind, Revision};

const CACHE_MAGIC: &[u8; 8] = b"AEQRY001";
const CACHE_VERSION: u32 = 1;

/// Outcome of loading a persisted cache file from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheLoadStatus {
    Loaded,
    NotFound,
    CorruptedRecovered,
}

impl QueryDb {
    /// Atomically persist the database state to `path` using a temporary file
    /// and rename, protected by a magic header and trailing FNV-1a checksum.
    pub fn save_cache(&self, path: &Path) -> Result<(), QueryError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| QueryError::Io(err.to_string()))?;
        }

        let payload = self.encode_cache();
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("ae_query_cache"),
            std::process::id()
        );
        let tmp_path = path.with_file_name(tmp_name);

        let write_result = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&payload)?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(QueryError::Io(err.to_string()));
        }

        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(QueryError::Io(err.to_string()));
        }

        Ok(())
    }

    /// Load a persisted [`QueryDb`] from `path`, recovering cleanly into
    /// [`CacheLoadStatus::CorruptedRecovered`] on truncated or bit-flipped data.
    pub fn load_cache(path: &Path) -> Result<(Self, CacheLoadStatus), QueryError> {
        let mut bytes = Vec::new();
        match File::open(path) {
            Ok(mut file) => {
                file.read_to_end(&mut bytes)
                    .map_err(|err| QueryError::Io(err.to_string()))?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::new(), CacheLoadStatus::NotFound));
            }
            Err(err) => return Err(QueryError::Io(err.to_string())),
        }

        match Self::decode_cache(&bytes) {
            Some(db) => Ok((db, CacheLoadStatus::Loaded)),
            None => Ok((Self::new(), CacheLoadStatus::CorruptedRecovered)),
        }
    }

    /// Replace `self` with the cache loaded from `path`.
    pub fn reload_cache(&mut self, path: &Path) -> Result<CacheLoadStatus, QueryError> {
        let (db, status) = Self::load_cache(path)?;
        *self = db;
        Ok(status)
    }

    fn encode_cache(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(CACHE_MAGIC);
        write_u32(&mut out, CACHE_VERSION);
        write_u64(&mut out, self.revision.0);

        write_u32(&mut out, self.sources.len() as u32);
        for (&file_id, source) in &self.sources {
            write_u32(&mut out, file_id.0);
            write_str(&mut out, &source.path);
            write_str(&mut out, &source.text);
            write_u64(&mut out, source.fingerprint.0);
            write_u64(&mut out, source.changed_at.0);
            let imports = self.explicit_imports.get(&file_id);
            write_u32(&mut out, imports.map_or(0, Vec::len) as u32);
            if let Some(list) = imports {
                for &dep in list {
                    write_u32(&mut out, dep.0);
                }
            }
        }

        write_u32(&mut out, self.interface_cache.len() as u32);
        for (&file_id, entry) in &self.interface_cache {
            write_u32(&mut out, file_id.0);
            write_u64(&mut out, entry.value_fingerprint.0);
            write_u64(&mut out, entry.verified_at.0);
            write_u64(&mut out, entry.changed_at.0);
            write_deps(&mut out, &entry.dependencies);
        }

        write_u32(&mut out, self.check_cache.len() as u32);
        for (&file_id, entry) in &self.check_cache {
            write_u32(&mut out, file_id.0);
            write_u32(&mut out, entry.value.declaration_count as u32);
            write_u32(&mut out, entry.value.diagnostic_count as u32);
            write_u32(&mut out, entry.value.imported_interfaces.len() as u32);
            for &(dep_id, dep_fp) in &entry.value.imported_interfaces {
                write_u32(&mut out, dep_id.0);
                write_u64(&mut out, dep_fp.0);
            }
            write_u64(&mut out, entry.value_fingerprint.0);
            write_u64(&mut out, entry.verified_at.0);
            write_u64(&mut out, entry.changed_at.0);
            write_deps(&mut out, &entry.dependencies);
        }

        let checksum = Fingerprint::from_bytes(&out);
        write_u64(&mut out, checksum.0);
        out
    }

    fn decode_cache(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < CACHE_MAGIC.len() + 4 + 8 {
            return None;
        }
        let payload_len = bytes.len().checked_sub(8)?;
        let (payload, checksum_bytes) = bytes.split_at(payload_len);
        let expected_checksum = u64::from_le_bytes(checksum_bytes.try_into().ok()?);
        if Fingerprint::from_bytes(payload).0 != expected_checksum {
            return None;
        }

        let mut reader = SliceReader::new(payload);
        if reader.read_bytes(CACHE_MAGIC.len())? != CACHE_MAGIC {
            return None;
        }
        if reader.read_u32()? != CACHE_VERSION {
            return None;
        }

        let mut db = Self::new();
        db.revision = Revision(reader.read_u64()?);

        let source_count = reader.read_u32()? as usize;
        for _ in 0..source_count {
            let file_id = FileId(reader.read_u32()?);
            let path = reader.read_str()?;
            let text = reader.read_str()?;
            let fingerprint = Fingerprint(reader.read_u64()?);
            let changed_at = Revision(reader.read_u64()?);
            let import_count = reader.read_u32()? as usize;
            let mut imports = Vec::with_capacity(import_count);
            for _ in 0..import_count {
                imports.push(FileId(reader.read_u32()?));
            }
            db.path_to_file.insert(path.clone(), file_id);
            db.sources.insert(
                file_id,
                SourceEntry { path, text, fingerprint, changed_at },
            );
            if !imports.is_empty() {
                db.explicit_imports.insert(file_id, imports);
            }
        }

        let iface_count = reader.read_u32()? as usize;
        for _ in 0..iface_count {
            let file_id = FileId(reader.read_u32()?);
            let fp = Fingerprint(reader.read_u64()?);
            let verified_at = Revision(reader.read_u64()?);
            let changed_at = Revision(reader.read_u64()?);
            let dependencies = reader.read_deps()?;
            db.interface_cache.insert(
                file_id,
                MemoEntry {
                    value: fp,
                    value_fingerprint: fp,
                    verified_at,
                    changed_at,
                    dependencies,
                },
            );
        }

        let check_count = reader.read_u32()? as usize;
        for _ in 0..check_count {
            let file_id = FileId(reader.read_u32()?);
            let declaration_count = reader.read_u32()? as usize;
            let diagnostic_count = reader.read_u32()? as usize;
            let iface_len = reader.read_u32()? as usize;
            let mut imported_interfaces = Vec::with_capacity(iface_len);
            for _ in 0..iface_len {
                let dep_id = FileId(reader.read_u32()?);
                let dep_fp = Fingerprint(reader.read_u64()?);
                imported_interfaces.push((dep_id, dep_fp));
            }
            let value_fingerprint = Fingerprint(reader.read_u64()?);
            let verified_at = Revision(reader.read_u64()?);
            let changed_at = Revision(reader.read_u64()?);
            let dependencies = reader.read_deps()?;
            let summary = CheckSummary {
                file: file_id,
                declaration_count,
                diagnostic_count,
                imported_interfaces,
                fingerprint: value_fingerprint,
            };
            db.check_cache.insert(
                file_id,
                MemoEntry {
                    value: summary,
                    value_fingerprint,
                    verified_at,
                    changed_at,
                    dependencies,
                },
            );
        }

        if !reader.is_empty() {
            return None;
        }

        Some(db)
    }
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_str(out: &mut Vec<u8>, text: &str) {
    write_u32(out, text.len() as u32);
    out.extend_from_slice(text.as_bytes());
}

fn write_deps(out: &mut Vec<u8>, deps: &[(QueryKey, Fingerprint)]) {
    write_u32(out, deps.len() as u32);
    for &(key, fp) in deps {
        out.push(key.kind.to_tag());
        write_u32(out, key.file.0);
        write_u64(out, fp.0);
    }
}

struct SliceReader<'a> {
    data: &'a [u8],
}

impl<'a> SliceReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        if self.data.len() < len {
            return None;
        }
        let (head, tail) = self.data.split_at(len);
        self.data = tail;
        Some(head)
    }

    fn read_u8(&mut self) -> Option<u8> {
        let bytes = self.read_bytes(1)?;
        Some(bytes[0])
    }

    fn read_u32(&mut self) -> Option<u32> {
        let bytes = self.read_bytes(4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let bytes = self.read_bytes(8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read_str(&mut self) -> Option<String> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    fn read_deps(&mut self) -> Option<Vec<(QueryKey, Fingerprint)>> {
        let len = self.read_u32()? as usize;
        let mut deps = Vec::with_capacity(len.min(1024));
        for _ in 0..len {
            let kind = QueryKind::from_tag(self.read_u8()?)?;
            let file = FileId(self.read_u32()?);
            let fp = Fingerprint(self.read_u64()?);
            deps.push((QueryKey { kind, file }, fp));
        }
        Some(deps)
    }
}
