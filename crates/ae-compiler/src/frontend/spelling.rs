//! Container type spellings.
//!
//! `Vec[T]`/`Map[K, V]` are the 1.0 spellings and the lowercase `vec[T]`/
//! `map[K, V]` forms stay available in 0.x editions (B1). Every consumer of a
//! *type spelling string* goes through this module, so an edition-2026 source
//! lowers exactly like the equivalent 0.x source: generic inference, the layout
//! queries and pointer retags must not care which spelling named the family.

/// The two container families a bracket spelling can name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ContainerFamily {
    Vector,
    Map,
}

/// Split a container type spelling into its family and its bracket contents.
///
/// `vec[T]` / `Vec[T]` answer `(Vector, "T")`; `map[K, V]` / `Map[K, V]` answer
/// `(Map, "K, V")`. The contents are trimmed but not parsed — a vector has one
/// argument and a map has two, and each caller splits the map pair itself.
/// `None` for any other name, a missing bracket, or trailing text.
pub(super) fn container_spelling(raw: &str) -> Option<(ContainerFamily, &str)> {
    let raw = raw.trim();
    let open = raw.find('[')?;
    if !raw.ends_with(']') {
        return None;
    }
    let family = match raw[..open].trim() {
        "vec" | "Vec" => ContainerFamily::Vector,
        "map" | "Map" => ContainerFamily::Map,
        _ => return None,
    };
    Some((family, raw[open + 1..raw.len() - 1].trim()))
}
