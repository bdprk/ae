use std::fs;
use std::path::Path;

// The parser owns the list used for manifest validation and diagnostics.
pub(super) const SUPPORTED_EDITIONS: &[&str] = ae_compiler::frontend::Edition::SUPPORTED;
const CURRENT_EDITION: &str = "2026";

pub(super) const PACKAGE_NAME_ERROR: &str = "package.name must have 1 to 64 lowercase letters, digits, underscores or hyphens";

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
    })
}

/// The numeric core of the compiler's release version. `CARGO_PKG_VERSION`
/// may carry a pre-release suffix (`1.0.0-rc.1`); package manifests accept
/// only three numeric components, so templates and minimum-version checks use
/// the core.
fn compiler_version_core() -> &'static str {
    env!("CARGO_PKG_VERSION")
        .split(['-', '+'])
        .next()
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

pub(super) fn manifest_text(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"{CURRENT_EDITION}\"\nae = \"{}\"\n",
        compiler_version_core(),
    )
}

pub(super) struct Manifest {
    pub(super) name: String,
    pub(super) version: Version,
    pub(super) edition: String,
    pub(super) dependencies: toml::Table,
    // S3.2: `[dev-dependencies]` join the graph only for `ae test`, and only
    // from the root package. Same entry rules as `[dependencies]`.
    pub(super) dev_dependencies: toml::Table,
    pub(super) forbid_unsafe: bool,
    pub(super) authority: std::collections::BTreeMap<String, bool>,
    pub(super) digest: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Version {
    pub(super) major: u64,
    pub(super) minor: u64,
    pub(super) patch: u64,
}

impl Version {
    pub(super) fn parse(text: &str, allow_missing_patch: bool) -> Option<Self> {
        let (major, minor, patch) = parse_version(text, allow_missing_patch)?;
        Some(Self { major, minor, patch })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// An MVS-compatible caret requirement: 0.3 admits 0.3.x but not 0.4.0.
#[derive(Clone, Copy)]
enum RequirementOp {
    /// `1.2` or `^1.2`: the MVS-compatible caret range.
    Caret,
    /// `~1.2`: patch-level for a minor.
    Tilde,
    /// `>=1.2`, `>1.2`, `<1.2`, `<=1.2`, `=1.2`.
    GreaterEqual,
    Greater,
    Less,
    LessEqual,
    Exact,
}

#[derive(Clone)]
pub(super) struct Requirement {
    text: String,
    op: RequirementOp,
    version: Version,
    ceiling: Option<Version>,
}

impl Requirement {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (op, rest) = if let Some(rest) = text.strip_prefix(">=") {
            (RequirementOp::GreaterEqual, rest)
        } else if let Some(rest) = text.strip_prefix("<=") {
            (RequirementOp::LessEqual, rest)
        } else if let Some(rest) = text.strip_prefix('>') {
            (RequirementOp::Greater, rest)
        } else if let Some(rest) = text.strip_prefix('<') {
            (RequirementOp::Less, rest)
        } else if let Some(rest) = text.strip_prefix('=') {
            (RequirementOp::Exact, rest)
        } else if let Some(rest) = text.strip_prefix('^') {
            (RequirementOp::Caret, rest)
        } else if let Some(rest) = text.strip_prefix('~') {
            (RequirementOp::Tilde, rest)
        } else {
            (RequirementOp::Caret, text)
        };
        let version = Version::parse(rest.trim(), true)?;
        let ceiling = match op {
            RequirementOp::Caret => Some(if version.major > 0 {
                Version { major: version.major + 1, minor: 0, patch: 0 }
            } else if version.minor > 0 {
                Version { major: 0, minor: version.minor + 1, patch: 0 }
            } else {
                Version { major: 0, minor: 0, patch: version.patch + 1 }
            }),
            RequirementOp::Tilde => Some(Version { major: version.major, minor: version.minor + 1, patch: 0 }),
            RequirementOp::GreaterEqual | RequirementOp::Greater | RequirementOp::Less | RequirementOp::LessEqual | RequirementOp::Exact => None,
        };
        Some(Self { text: text.to_owned(), op, version, ceiling })
    }

    pub(super) fn contains(&self, version: Version) -> bool {
        match self.op {
            RequirementOp::Caret | RequirementOp::Tilde => version >= self.version && self.ceiling.is_some_and(|ceiling| version < ceiling),
            RequirementOp::GreaterEqual => version >= self.version,
            RequirementOp::Greater => version > self.version,
            RequirementOp::Less => version < self.version,
            RequirementOp::LessEqual => version <= self.version,
            RequirementOp::Exact => version == self.version,
        }
    }
}

impl std::fmt::Display for Requirement {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// One parsed dependency table entry. `relative`, `archive_override` and
/// `registry` name the source; `requirement` is the optional SemVer range that
/// path dependencies are checked against and registry candidates are filtered
/// by.
pub(super) struct DependencySpec {
    pub(super) alias: String,
    pub(super) relative: Option<String>,
    pub(super) archive_override: Option<String>,
    pub(super) registry: Option<String>,
    pub(super) requirement: Option<Requirement>,
}

/// Adds the root package's `[dev-dependencies]` to its build dependency table
/// for `ae test`. Conflicts were rejected when the manifest was parsed, so a
/// byte-identical duplicate keeps its existing entry.
pub(super) fn merge_dev_dependencies(dependencies: &mut toml::Table, dev_dependencies: toml::Table) {
    for (alias, dependency) in dev_dependencies {
        dependencies.entry(alias).or_insert(dependency);
    }
}

pub(super) fn dependency_specs(path: &Path, dependencies: &toml::Table) -> Result<Vec<DependencySpec>, String> {
    let mut specs = Vec::with_capacity(dependencies.len());
    for (alias, dependency) in dependencies {
        let table = dependency.as_table().ok_or_else(|| {
            format!("{}: dependency resolution for '{alias}' requires a nonempty path table", path.display())
        })?;
        let mut relative: Option<String> = None;
        let mut archive_override: Option<String> = None;
        let mut registry: Option<String> = None;
        let mut requirement = None;
        for (key, value) in table {
            match key.as_str() {
                "path" => relative = value.as_str().map(str::to_owned),
                "archive" => {
                    archive_override = Some(value.as_str().ok_or_else(|| {
                        format!("{}: dependency '{alias}' archive must be a string", path.display())
                    })?.to_owned());
                }
                "registry" => {
                    registry = Some(value.as_str().ok_or_else(|| {
                        format!("{}: dependency '{alias}' registry must be a string", path.display())
                    })?.to_owned());
                }
                "version" => {
                    let text = value.as_str().ok_or_else(|| {
                        format!("{}: dependency '{alias}' version must be a string", path.display())
                    })?;
                    requirement = Some(Requirement::parse(text).ok_or_else(|| {
                        format!("{}: dependency '{alias}' version '{text}' must be a major.minor version such as 0.3", path.display())
                    })?);
                }
                other => return Err(format!("{}: dependency '{alias}' has unsupported key '{other}'", path.display())),
            }
        }
        if relative.is_some() && archive_override.is_some() {
            return Err(format!("{}: dependency '{alias}' cannot specify both 'path' and 'archive'", path.display()));
        }
        if relative.is_some() && registry.is_some() {
            return Err(format!("{}: dependency '{alias}' cannot specify both 'path' and 'registry'", path.display()));
        }
        if archive_override.is_some() && registry.is_some() {
            return Err(format!("{}: dependency '{alias}' cannot specify both 'archive' and 'registry'", path.display()));
        }
        if registry.is_some() && requirement.is_none() {
            return Err(format!("{}: dependency '{alias}' with 'registry' requires a 'version'", path.display()));
        }
        specs.push(DependencySpec {
            alias: alias.clone(),
            relative,
            archive_override,
            registry,
            requirement,
        });
    }
    Ok(specs)
}

pub(super) fn read_manifest(manifest: &Path) -> Result<Manifest, String> {
    let source = fs::read_to_string(manifest)
        .map_err(|error| format!("{}: {error}", manifest.display()))?;
    parse_manifest_str(manifest, &source)
}

pub(super) fn parse_manifest_str(manifest: &Path, source: &str) -> Result<Manifest, String> {
    let fail = |message: &str| format!("{}: {message}", manifest.display());
    let mut document = source.parse::<toml::Table>().map_err(|error| fail(&error.to_string()))?;
    let package = document.get("package").and_then(toml::Value::as_table)
        .ok_or_else(|| fail("expected a [package] table"))?;
    let field = |key| package.get(key).and_then(toml::Value::as_str)
        .ok_or_else(|| fail(&format!("package.{key} must be a string")));

    let name = field("name")?;
    if !valid_name(name) {
        return Err(fail(PACKAGE_NAME_ERROR));
    }

    let version = Version::parse(field("version")?, false)
        .ok_or_else(|| fail("package.version must be a three-component version such as 0.1.0"))?;
    let edition = match package.get("edition") {
        None => "0.1".to_owned(),
        Some(toml::Value::String(edition)) => edition.clone(),
        Some(_) => return Err(fail("package.edition must be a string such as 0.2")),
    };
    if !SUPPORTED_EDITIONS.contains(&edition.as_str()) {
        return Err(fail(&format!(
            "package.edition is not supported; this toolchain accepts: {}",
            SUPPORTED_EDITIONS.join(", ")
        )));
    }
    let floor = field("ae")?;
    let minimum = Version::parse(floor, true).ok_or_else(|| {
        fail("package.ae must be a toolchain version such as 0.1 or 0.1.1")
    })?;
    let current = Version::parse(compiler_version_core(), false)
        .ok_or_else(|| fail("invalid compiler release version"))?;
    if minimum > current {
        return Err(fail(&format!("package requires ae {floor} or later, installed version is {current}")));
    }

    let name = name.to_owned();
    let forbid_unsafe = match document.get("unsafe") {
        None => false,
        Some(value) => {
            let table = value.as_table().ok_or_else(|| fail("expected an [unsafe] table"))?;
            if let Some(key) = table.keys().find(|k| k.as_str() != "forbid") {
                return Err(fail(&format!("unknown unsafe setting '{key}'")));
            }
            match table.get("forbid") {
                None => false,
                Some(v) => v.as_bool().ok_or_else(|| fail("unsafe.forbid must be a boolean"))?,
            }
        }
    };
    let mut authority = std::collections::BTreeMap::new();
    if let Some(value) = document.get("authority") {
        let table = value.as_table().ok_or_else(|| fail("expected an [authority] table"))?;
        for (capability, enabled) in table {
            let flag = enabled.as_bool().ok_or_else(|| fail(&format!("authority.{capability} must be a boolean")))?;
            authority.insert(capability.clone(), flag);
        }
    }
    let mut dependencies = match document.remove("dependencies") {
        None => toml::Table::new(),
        Some(toml::Value::Table(table)) => table,
        Some(_) => return Err(fail("expected a [dependencies] table")),
    };
    let dev_dependencies = match document.remove("dev-dependencies") {
        None => toml::Table::new(),
        Some(toml::Value::Table(table)) => table,
        Some(_) => return Err(fail("expected a [dev-dependencies] table")),
    };
    if let Some(targets) = document.remove("target") {
        let targets = targets.as_table().ok_or_else(|| fail("expected a [target] table"))?;
        for (selector, value) in targets {
            let condition = selector.strip_prefix("cfg(").and_then(|prefix| prefix.strip_suffix(')'))
                .and_then(platform_matches)
                .ok_or_else(|| fail(&format!("unsupported target selector '{selector}'")))?;
            let table = value.as_table().filter(|table| table.len() == 1)
                .and_then(|table| table.get("dependencies")).and_then(toml::Value::as_table)
                .ok_or_else(|| fail(&format!("target '{selector}' requires a dependencies table")))?;
            if condition {
                for (alias, dependency) in table {
                    if let Some(previous) = dependencies.get(alias) {
                        if previous != dependency {
                            return Err(fail(&format!("multiple active declarations for dependency '{alias}'")));
                        }
                    } else {
                        dependencies.insert(alias.clone(), dependency.clone());
                    }
                }
            }
        }
    }
    for (alias, dependency) in &dev_dependencies {
        if dependencies.get(alias).is_some_and(|previous| previous != dependency) {
            return Err(fail(&format!("multiple active declarations for dependency '{alias}'")));
        }
    }
    Ok(Manifest { name, version, edition, forbid_unsafe, authority, dependencies, dev_dependencies, digest: ae_compiler::sha256::hex(source.as_bytes()) })
}

fn platform_matches(platform: &str) -> Option<bool> {
    Some(match platform {
        "windows" => cfg!(windows),
        "unix" => cfg!(unix),
        "x86_64" => cfg!(target_arch = "x86_64"),
        "arm64" => cfg!(target_arch = "aarch64"),
        _ => return None,
    })
}

fn parse_version(value: &str, allow_missing_patch: bool) -> Option<(u64, u64, u64)> {
    fn component(text: &str) -> Option<u64> {
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit())
            || (text.len() > 1 && text.starts_with('0'))
        {
            return None;
        }
        text.parse().ok()
    }

    let mut parts = value.split('.');
    let major = component(parts.next()?)?;
    let minor = component(parts.next()?)?;
    let patch = match parts.next() {
        Some(text) => component(text)?,
        None if allow_missing_patch => 0,
        None => return None,
    };
    (parts.next().is_none()).then_some((major, minor, patch))
}

#[cfg(test)]
mod requirement_tests {
    use super::{Requirement, Version};

    fn v(text: &str) -> Version {
        Version::parse(text, false).unwrap()
    }

    #[test]
    fn range_operators_accept_the_expected_versions() {
        let caret = Requirement::parse("0.3").unwrap();
        assert!(caret.contains(v("0.3.0")) && caret.contains(v("0.3.9")) && !caret.contains(v("0.4.0")));
        let tilde = Requirement::parse("~0.3.1").unwrap();
        assert!(tilde.contains(v("0.3.5")) && !tilde.contains(v("0.4.0")) && !tilde.contains(v("0.3.0")));
        let at_least = Requirement::parse(">=0.3").unwrap();
        assert!(at_least.contains(v("0.4.0")) && !at_least.contains(v("0.2.9")));
        let below = Requirement::parse("<1.0").unwrap();
        assert!(below.contains(v("0.9.9")) && !below.contains(v("1.0.0")));
        let exact = Requirement::parse("=0.3.1").unwrap();
        assert!(exact.contains(v("0.3.1")) && !exact.contains(v("0.3.2")));
    }
}

#[cfg(test)]
mod fuzz_tests {
    use super::parse_manifest_str;
    use std::path::Path;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn usize(&mut self, bound: usize) -> usize {
            if bound == 0 {
                0
            } else {
                (self.next() as usize) % bound
            }
        }
    }

    const SEEDS: &[&str] = &[
        "",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nae = \"0.1\"\n",
        "[package]\nname = \"bad name!\"\nversion = \"0.1.0\"\nae = \"0.1\"\n",
        "[package]\nname = \"app\"\nversion = \"01.0.0\"\nae = \"0.1\"\n",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nae = \"999.0\"\n",
        "package = 123\ndependencies = [1, 2]\ntarget = \"x86_64\"\n",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nae = \"0.1\"\n[dependencies]\nfoo = \"^1.0\"\nbar = { path = \"/abs/path\", version = \"bad\" }\n",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nae = \"0.1\"\n[target.linux]\ndependencies = { bad = 42 }\n",
    ];

    const FRAGMENTS: &[&str] = &[
        "[package]", "[dependencies]", "[target]", "name = ", "version = ", "ae = ", "path = ",
        "\"0.1.0\"", "\"../dep\"", "\"\"", "123", "true", "[]", "{}", "=", "\n", "\"", "#", "中", "😀",
    ];

    fn mutate_toml(rng: &mut Rng, base: &str) -> String {
        let mut chars: Vec<char> = base.chars().collect();
        let ops = 1 + rng.usize(5);
        for _ in 0..ops {
            match rng.usize(3) {
                0 if !chars.is_empty() => {
                    let len = rng.usize(chars.len() + 1);
                    chars.truncate(len);
                }
                1 if !chars.is_empty() => {
                    let start = rng.usize(chars.len());
                    let end = start + rng.usize(chars.len() - start + 1);
                    chars.drain(start..end);
                }
                _ => {
                    let frag = FRAGMENTS[rng.usize(FRAGMENTS.len())];
                    let pos = rng.usize(chars.len() + 1);
                    chars.splice(pos..pos, frag.chars());
                }
            }
        }
        chars.into_iter().collect()
    }

    #[test]
    fn deterministic_fuzz_manifest_parser_zero_panics() {
        let mut rng = Rng(0x517C_C1B7_2722_0A95);
        let manifest_path = Path::new("fuzz/ae.toml");

        for &seed in SEEDS {
            let _ = parse_manifest_str(manifest_path, seed);
            for (idx, _) in seed.char_indices() {
                let _ = parse_manifest_str(manifest_path, &seed[..idx]);
            }
        }

        for i in 0..2000 {
            let base = SEEDS[i % SEEDS.len()];
            let mutated = mutate_toml(&mut rng, base);
            let _ = parse_manifest_str(manifest_path, &mutated);
        }
    }
}
