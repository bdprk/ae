#!/usr/bin/env python3
"""Generate std/core/unicode_width.ae and the UAX #29 conformance fixture.

Data version: Unicode 18.0.0 (UCD latest, fetched 2026-12-18).

Regenerate:
    python3 scripts/generate_unicode_tables.py --download --fixtures
    python3 scripts/generate_unicode_tables.py --ucd-dir /tmp/ucd-data --fixtures

The script reads these files from the UCD directory (or downloads them from
https://www.unicode.org/Public/UCD/latest/ucd/ when --download is given):

    auxiliary/GraphemeBreakProperty.txt
    auxiliary/GraphemeBreakTest.txt
    emoji/emoji-data.txt
    EastAsianWidth.txt
    DerivedCoreProperties.txt
    extracted/DerivedGeneralCategory.txt

`--check` regenerates in memory and fails when std/core/unicode_width.ae or
the generated fixture differs from the checked-in copy.
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys
import tempfile
import urllib.request

UCD_VERSION = "18.0.0"
UCD_BASE = "https://www.unicode.org/Public/UCD/latest/ucd/"

UCD_FILES = (
    "auxiliary/GraphemeBreakProperty.txt",
    "auxiliary/GraphemeBreakTest.txt",
    "emoji/emoji-data.txt",
    "EastAsianWidth.txt",
    "DerivedCoreProperties.txt",
    "extracted/DerivedGeneralCategory.txt",
)

RANGE_RE = re.compile(
    r"^([0-9A-F]+)(?:\.\.([0-9A-F]+))?\s*;\s*([^#]+?)\s*(?:#.*)?$"
)
VERSION_RE = re.compile(r"(\d+\.\d+\.\d+)")

MAX_CP = 0x10FFFF

GCB_CLASSES = {
    "CR": 1,
    "LF": 2,
    "Control": 3,
    "Extend": 4,
    "ZWJ": 5,
    "Regional_Indicator": 6,
    "Prepend": 7,
    "SpacingMark": 8,
    "L": 9,
    "V": 10,
    "T": 11,
    "LV": 12,
    "LVT": 13,
}

INCB_CLASSES = {"Consonant": 1, "Linker": 2, "Extend": 3}


def parse_ranges(path: pathlib.Path):
    ranges = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        match = RANGE_RE.match(line)
        if not match:
            continue
        lo = int(match.group(1), 16)
        hi = int(match.group(2) or match.group(1), 16)
        value = re.sub(r"\s+", " ", match.group(3)).strip()
        ranges.append((lo, hi, value))
    return ranges


def file_version(path: pathlib.Path) -> str:
    for line in path.read_text(encoding="utf-8").splitlines()[:12]:
        if "Version:" in line or "-" in line and ".txt" in line:
            match = VERSION_RE.search(line)
            if match:
                return match.group(1)
    raise SystemExit(f"cannot determine Unicode version in {path}")


def check_versions(ucd_dir: pathlib.Path) -> str:
    versions = {}
    for relative in UCD_FILES:
        path = ucd_dir / relative
        if not path.is_file():
            raise SystemExit(f"missing UCD file: {path}")
        versions[relative] = file_version(path)
    distinct = sorted(set(versions.values()))
    if distinct != [UCD_VERSION]:
        detail = ", ".join(f"{name}={version}" for name, version in versions.items())
        raise SystemExit(
            f"expected UCD {UCD_VERSION}, found {distinct}: {detail}"
        )
    return UCD_VERSION


def download_ucd(ucd_dir: pathlib.Path) -> None:
    for relative in UCD_FILES:
        destination = ucd_dir / relative
        if destination.is_file():
            continue
        destination.parent.mkdir(parents=True, exist_ok=True)
        url = UCD_BASE + relative
        print(f"download {url}")
        with urllib.request.urlopen(url, timeout=120) as response:
            destination.write_bytes(response.read())


def fill(array: bytearray, lo: int, hi: int, value: int) -> None:
    array[lo : hi + 1] = bytes([value]) * (hi - lo + 1)


def load_property_segments(ucd_dir: pathlib.Path):
    size = MAX_CP + 1
    gcb = bytearray(size)
    incb = bytearray(size)
    flags = bytearray(size)  # bit0 EP, bit1 Emoji_Presentation, bit2 W/F, bit3 zero

    for lo, hi, value in parse_ranges(ucd_dir / "auxiliary/GraphemeBreakProperty.txt"):
        if value in GCB_CLASSES:
            fill(gcb, lo, hi, GCB_CLASSES[value])

    for lo, hi, value in parse_ranges(ucd_dir / "DerivedCoreProperties.txt"):
        if not value.startswith("InCB;"):
            continue
        incb_value = value.split(";", 1)[1].strip()
        if incb_value in INCB_CLASSES:
            fill(incb, lo, hi, INCB_CLASSES[incb_value])

    for lo, hi, value in parse_ranges(ucd_dir / "emoji/emoji-data.txt"):
        if value == "Extended_Pictographic":
            for cp in range(lo, hi + 1):
                flags[cp] |= 1
        elif value == "Emoji_Presentation":
            for cp in range(lo, hi + 1):
                flags[cp] |= 2

    for lo, hi, value in parse_ranges(ucd_dir / "EastAsianWidth.txt"):
        if value in ("W", "F"):
            for cp in range(lo, hi + 1):
                flags[cp] |= 4

    zero_categories = {"Mn", "Me", "Cf", "Zl", "Zp", "Cc"}
    for lo, hi, value in parse_ranges(
        ucd_dir / "extracted/DerivedGeneralCategory.txt"
    ):
        if value in zero_categories:
            for cp in range(lo, hi + 1):
                flags[cp] |= 8

    for cp in range(size):
        if gcb[cp] in (4, 5):  # GCB=Extend or ZWJ is zero width
            flags[cp] |= 8

    for lo, hi in (
        (0x1160, 0x11A7),
        (0x11A8, 0x11FF),
        (0xD7B0, 0xD7C6),
        (0xD7CB, 0xD7FB),
    ):
        for cp in range(lo, hi + 1):
            flags[cp] |= 8

    segments = []
    start = 0
    previous = gcb[0] | (incb[0] << 4) | (flags[0] << 6)
    for cp in range(1, size):
        value = gcb[cp] | (incb[cp] << 4) | (flags[cp] << 6)
        if value != previous:
            segments.append((start, cp - 1, previous))
            start = cp
            previous = value
    segments.append((start, MAX_CP, previous))
    return segments


def emit_tree(segments, lines, lo: int, hi: int, indent: int, variable: str = "cp") -> None:
    pad = "    " * indent
    if lo == hi:
        lines.append(f"{pad}return {segments[lo][2]};")
        return
    mid = (lo + hi) // 2
    lines.append(f"{pad}if {variable} < {segments[mid + 1][0]} {{")
    emit_tree(segments, lines, lo, mid, indent + 1, variable)
    lines.append(f"{pad}}} else {{")
    emit_tree(segments, lines, mid + 1, hi, indent + 1, variable)
    lines.append(f"{pad}}}")


AE_PREFIX = """// std/core/unicode_width.ae
// Display width and grapheme cluster boundaries for terminal layout.
//
// The range tables below are generated from Unicode @@VERSION@@ by
// scripts/generate_unicode_tables.py. Do not edit them by hand. Regenerate:
//
//     python3 scripts/generate_unicode_tables.py --download --fixtures
//
// Sources: GraphemeBreakProperty.txt, emoji-data.txt, EastAsianWidth.txt,
// DerivedCoreProperties.txt (Indic_Conjunct_Break) and
// DerivedGeneralCategory.txt.

use "./utf8.ae";

/// Decode the Unicode scalar value of the UTF-8 sequence starting at byte
/// offset `at`. An invalid or truncated sequence returns 0. `at` must be in
/// range.
#[stable]
pub fn unicode_scalar(raw: &vec, at: i64) -> i64 {
    let lead = raw[at];
    if lead < 128 { return lead; }
    let width = utf8_sequence_length(lead);
    if width < 2 || at + width > len(raw) { return 0; }
    if width == 2 {
        return ((lead &31) << 6) | (raw[at + 1] &63);
    }
    if width == 3 {
        return ((lead &15) << 12) | ((raw[at + 1] &63) << 6) | (raw[at + 2] &63);
    }
    return ((lead &7) << 18) | ((raw[at + 1] &63) << 12) | ((raw[at + 2] &63) << 6) | (raw[at + 3] &63);
}

// Grapheme_Cluster_Break class codes used by `unicode_gcb_class_from`:
// 0 Other, 1 CR, 2 LF, 3 Control, 4 Extend, 5 ZWJ, 6 Regional_Indicator,
// 7 Prepend, 8 SpacingMark, 9 L, 10 V, 11 T, 12 LV, 13 LVT.
fn unicode_gcb_class_from(cp: i64, props: i64) -> i64 {
    if (cp >= 4352 && cp <= 4447) || (cp >= 43360 && cp <= 43388) { return 9; }
    if (cp >= 4448 && cp <= 4519) || (cp >= 55216 && cp <= 55238) { return 10; }
    if (cp >= 4520 && cp <= 4607) || (cp >= 55243 && cp <= 55291) { return 11; }
    if cp >= 44032 && cp <= 55203 {
        if (cp - 44032) % 28 == 0 { return 12; }
        return 13;
    }
    return props &15;
}

fn unicode_gcb_class(cp: i64) -> i64 {
    return unicode_gcb_class_from(cp, unicode_props(cp));
}

fn unicode_prepend(cp: i64) -> bool {
    return unicode_gcb_class(cp) == 7;
}

fn unicode_incb_after(state: i64, props: i64) -> i64 {
    let kind = (props >> 4) &3;
    if kind == 2 { return 1; }
    if kind == 3 && (state == 1 || state == 2) { return 2; }
    return 0;
}

fn unicode_ri_after(run: i64, previous_gcb: i64, gcb: i64) -> i64 {
    if gcb != 6 { return 0; }
    if previous_gcb == 6 { return run + 1; }
    return 1;
}

fn unicode_emoji_after(state: i64, props: i64, gcb: i64) -> i64 {
    if (props &64) != 0 { return 1; }
    if gcb == 4 && (state == 1 || state == 2) { return 2; }
    if gcb == 5 && (state == 1 || state == 2) { return 3; }
    return 0;
}

/// Whether the code point is a combining mark, a format control or another
/// zero-column character.
#[stable]
pub fn unicode_zero_width(cp: i64) -> bool {
    return (unicode_props(cp) &512) != 0;
}

/// Whether the code point occupies two terminal columns: East Asian Wide or
/// Fullwidth, or an emoji with Emoji_Presentation.
#[stable]
pub fn unicode_wide(cp: i64) -> bool {
    return (unicode_props(cp) &384) != 0;
}

/// Terminal columns occupied by one code point: 0 for combining and format
/// characters, 2 for wide characters, 1 otherwise. Control characters report
/// 0; a caller that prints them owns the cursor movement they cause.
#[stable]
pub fn unicode_char_width(cp: i64) -> i64 {
    if cp <= 0 || cp > 1114111 { return 0; }
    let props = unicode_props(cp);
    if (props &512) != 0 { return 0; }
    if (props &384) != 0 { return 2; }
    return 1;
}

/// Terminal columns occupied by the whole string. Width is counted per
/// grapheme cluster: a combining sequence adds nothing to its base, a ZWJ
/// emoji family counts once, and a regional-indicator flag counts two.
/// ANSI escape sequences are ordinary characters here; strip them first
/// (`strip_ansi`).
#[stable]
pub fn unicode_text_width(text: &string) -> i64 {
    let raw = bytes(text);
    var width = 0;
    var at = 0;
    while at < len(raw) {
        let next = unicode_grapheme_next(text, at);
        width = width + unicode_cluster_width(&raw, at, next);
        at = next;
    }
    return width;
}

fn unicode_cluster_width(raw: &vec, at: i64, end: i64) -> i64 {
    let base = unicode_cluster_base(raw, at, end);
    if is_regional_indicator(base) && end > utf8_next_boundary(raw, at) {
        return 2;
    }
    if cluster_has_vs16(raw, at, end) && unicode_char_width(base) < 2 {
        return 2;
    }
    return unicode_char_width(base);
}

fn unicode_cluster_base(raw: &vec, at: i64, end: i64) -> i64 {
    var pos = at;
    while pos < end {
        let cp = unicode_scalar(raw, pos);
        if !unicode_prepend(cp) { return cp; }
        pos = utf8_next_boundary(raw, pos);
    }
    return 0;
}

/// The byte offset just past the grapheme cluster starting at `at`. The
/// cluster joins combining and spacing marks, variation selectors, emoji
/// modifiers, a ZWJ sequence, Indic conjuncts, a regional-indicator flag pair
/// and CRLF.
#[stable]
pub fn unicode_grapheme_next(text: &string, at: i64) -> i64 {
    let raw = bytes(text);
    let size = len(raw);
    if at < 0 || at >= size { return size; }
    var pos = utf8_next_boundary(&raw, at);
    let first = unicode_scalar(&raw, at);
    if first == 13 && pos < size && raw[pos] == 10 { return pos + 1; }
    let first_props = unicode_props(first);
    var previous_gcb = unicode_gcb_class_from(first, first_props);
    if previous_gcb == 1 || previous_gcb == 2 || previous_gcb == 3 { return pos; }
    var ri_run = 0;
    if previous_gcb == 6 { ri_run = 1; }
    var emoji_state = 0;
    if (first_props &64) != 0 { emoji_state = 1; }
    var incb_state = unicode_incb_after(0, first_props);
    while pos < size {
        let cp = unicode_scalar(&raw, pos);
        let props = unicode_props(cp);
        let gcb = unicode_gcb_class_from(cp, props);
        if gcb == 1 || gcb == 2 || gcb == 3 { break; }
        var joins = false;
        if previous_gcb == 9 && (gcb == 9 || gcb == 10 || gcb == 12 || gcb == 13) {
            joins = true;
        } else if (previous_gcb == 12 || previous_gcb == 10) && (gcb == 10 || gcb == 11) {
            joins = true;
        } else if (previous_gcb == 13 || previous_gcb == 11) && gcb == 11 {
            joins = true;
        } else if gcb == 4 || gcb == 5 || gcb == 8 {
            joins = true;
        } else if previous_gcb == 7 {
            joins = true;
        } else if (incb_state == 1 || incb_state == 2) && ((props >> 4) &3) == 1 {
            joins = true;
        } else if emoji_state == 3 && (props &64) != 0 {
            joins = true;
        } else if gcb == 6 && previous_gcb == 6 && ri_run % 2 == 1 {
            joins = true;
        }
        if !joins { break; }
        ri_run = unicode_ri_after(ri_run, previous_gcb, gcb);
        emoji_state = unicode_emoji_after(emoji_state, props, gcb);
        incb_state = unicode_incb_after(incb_state, props);
        previous_gcb = gcb;
        pos = utf8_next_boundary(&raw, pos);
    }
    return pos;
}

/// Byte offset of the grapheme cluster at `index`; an index at or beyond the
/// cluster count resolves to the end of the string.
#[stable]
pub fn unicode_grapheme_offset(text: &string, index: i64) -> i64 {
    let size = len(text);
    if index <= 0 { return 0; }
    var at = 0;
    var count = 0;
    while at < size && count < index {
        at = unicode_grapheme_next(text, at);
        count = count + 1;
    }
    return at;
}

/// Slice `text` by grapheme-cluster indices rather than bytes.
#[stable]
pub fn unicode_grapheme_slice(text: &string, start: i64, end: i64) -> string {
    let from = unicode_grapheme_offset(text, start);
    let to = unicode_grapheme_offset(text, end);
    if to <= from { return ""; }
    return slice(text, from, to);
}

/// Number of grapheme clusters in the string.
#[stable]
pub fn unicode_grapheme_count(text: &string) -> i64 {
    let raw = bytes(text);
    var count = 0;
    var at = 0;
    while at < len(raw) {
        at = unicode_grapheme_next(text, at);
        count = count + 1;
    }
    return count;
}

fn is_regional_indicator(cp: i64) -> bool {
    return cp >= 127462 && cp <= 127487;
}

// Whether the cluster `[at, end)` carries the emoji presentation selector.
fn cluster_has_vs16(raw: &vec, at: i64, end: i64) -> bool {
    var pos = at;
    while pos < end {
        if unicode_scalar(raw, pos) == 65039 { return true; }
        pos = utf8_next_boundary(raw, pos);
    }
    return false;
}

/// Truncate `text` to at most `max_cols` terminal display columns without
/// splitting a grapheme cluster or wide character.
#[stable]
pub fn unicode_truncate_cols(text: &string, max_cols: i64) -> string {
    if max_cols <= 0 { return ""; }
    let total = len(text);
    var at = 0;
    var cols = 0;
    while at < total {
        let next = unicode_grapheme_next(text, at);
        let cluster = slice(text, at, next);
        let w = unicode_text_width(cluster);
        if cols + w > max_cols {
            break;
        }
        cols = cols + w;
        at = next;
    }
    return slice(text, 0, at);
}

/// Wrap `text` into lines of at most `max_cols` display columns without
/// splitting a grapheme cluster or wide character. A single indivisible
/// cluster wider than `max_cols` occupies one line by itself.
#[stable]
pub fn unicode_wrap_cols(text: &string, max_cols: i64) -> Vec[string] {
    var out_lines: Vec[string] = Vec[];
    if max_cols <= 0 { return out_lines; }
    let total = len(text);
    if total == 0 {
        push(out_lines, "");
        return out_lines;
    }
    var line_start = 0;
    var at = 0;
    var cols = 0;
    while at < total {
        let next = unicode_grapheme_next(text, at);
        let cluster = slice(text, at, next);
        if cluster == "\\n" || cluster == "\\r\\n" || cluster == "\\r" {
            push(out_lines, slice(text, line_start, at));
            line_start = next;
            at = next;
            cols = 0;
            continue;
        }
        let w = unicode_text_width(cluster);
        if cols > 0 && cols + w > max_cols {
            push(out_lines, slice(text, line_start, at));
            line_start = at;
            cols = 0;
        }
        cols = cols + w;
        at = next;
    }
    if line_start < total {
        push(out_lines, slice(text, line_start, total));
    }
    return out_lines;
}

// == BEGIN GENERATED UNICODE TABLES ==
// Packed code point properties:
// bits 0..3   Grapheme_Cluster_Break class (see unicode_gcb_class_from)
// bits 4..5   Indic_Conjunct_Break: 1 Consonant, 2 Linker, 3 Extend
// bit 6       Extended_Pictographic
// bit 7       Emoji_Presentation
// bit 8       East_Asian_Width W or F
// bit 9       zero width (Mn, Me, Cf, Zl, Zp, Cc, GCB Extend/ZWJ, Hangul V/T)
fn unicode_props(cp: i64) -> i64 {
    if cp < 0 || cp > 1114111 { return 0; }
"""

AE_SUFFIX = """// == END GENERATED UNICODE TABLES ==
"""


def page_segments(pattern):
    segments = []
    start = 0
    previous = pattern[0]
    for low in range(1, 256):
        if pattern[low] != previous:
            segments.append((start, low - 1, previous))
            start = low
            previous = pattern[low]
    segments.append((start, 255, previous))
    return segments


def render_ae(version: str, segments):
    values = [0] * (MAX_CP + 1)
    for lo, hi, value in segments:
        values[lo : hi + 1] = [value] * (hi - lo + 1)

    pattern_index = {}
    patterns = []
    page_map = []
    for page in range(MAX_CP // 256 + 1):
        pattern = tuple(values[page * 256 : (page + 1) * 256])
        if pattern not in pattern_index:
            pattern_index[pattern] = len(patterns)
            patterns.append(pattern)
        page_map.append(pattern_index[pattern])

    runs = []
    start = 0
    previous = page_map[0]
    for page in range(1, len(page_map)):
        if page_map[page] != previous:
            runs.append((start, page - 1, previous))
            start = page
            previous = page_map[page]
    runs.append((start, len(page_map) - 1, previous))

    lines = [
        AE_PREFIX.replace("@@VERSION@@", version).rstrip(),
        "    let page = cp >> 8;",
        "    let low = cp &255;",
    ]

    def emit_page_tree(lo: int, hi: int, indent: int) -> None:
        pad = "    " * indent
        if lo == hi:
            page_id = runs[lo][2]
            if any(patterns[page_id]):
                lines.append(f"{pad}return unicode_page_{page_id}(low);")
            else:
                lines.append(f"{pad}return 0;")
            return
        mid = (lo + hi) // 2
        lines.append(f"{pad}if page < {runs[mid + 1][0]} {{")
        emit_page_tree(lo, mid, indent + 1)
        lines.append(f"{pad}}} else {{")
        emit_page_tree(mid + 1, hi, indent + 1)
        lines.append(f"{pad}}}")

    emit_page_tree(0, len(runs) - 1, 1)
    lines.append("}")

    for page_id, pattern in enumerate(patterns):
        if not any(pattern):
            continue
        lines.append("")
        lines.append(f"fn unicode_page_{page_id}(low: i64) -> i64 {{")
        tree = []
        page_ranges = page_segments(pattern)
        emit_tree(page_ranges, tree, 0, len(page_ranges) - 1, 1, "low")
        lines.extend(tree)
        lines.append("}")

    page_functions = sum(1 for pattern in patterns if any(pattern))
    return "\n".join(lines) + "\n" + AE_SUFFIX, len(patterns), page_functions


def parse_grapheme_test(path: pathlib.Path):
    cases = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        if not raw or raw.startswith("#"):
            continue
        body = raw.split("#", 1)[0]
        tokens = re.findall(r"[÷×]|[0-9A-F]{4,6}", body)
        code_points = []
        boundaries = []
        offset = 0
        for token in tokens:
            if token == "÷":
                if code_points:
                    boundaries.append(offset)
            elif token == "×":
                continue
            else:
                code_points.append(int(token, 16))
                offset += utf8_length(int(token, 16))
        cases.append((code_points, boundaries))
    return cases


def utf8_length(cp: int) -> int:
    if cp < 0x80:
        return 1
    if cp < 0x800:
        return 2
    if cp < 0x10000:
        return 3
    return 4


def render_fixture(version: str, cases) -> str:
    lines = [
        "// Generated from GraphemeBreakTest-%s.txt by "
        "scripts/generate_unicode_tables.py." % version,
        "// Every official UAX #29 grapheme break test case is checked for "
        "cluster count and every cluster boundary.",
        "",
        'use "std/core/unicode_width.ae";',
        "",
        "fn cp(value: i64) -> string {",
        "    return to_string(value as u32 as char);",
        "}",
        "",
    ]
    for index, (code_points, boundaries) in enumerate(cases):
        parts = [f"cp({cp})" for cp in code_points]
        expression = " + ".join(parts) if parts else '""'
        lines.append(f"fn case_{index:03d}() -> i64 {{")
        lines.append(f"    let s = {expression};")
        lines.append(f"    if unicode_grapheme_count(s) != {len(boundaries)} {{ return 1; }}")
        for cluster in range(1, len(boundaries) + 1):
            lines.append(
                f"    if unicode_grapheme_offset(s, {cluster}) != {boundaries[cluster - 1]} {{ return 1; }}"
            )
        lines.append("    return 0;")
        lines.append("}")
        lines.append("")
    lines.append("fn main() {")
    lines.append("    var mismatches = 0;")
    for index in range(len(cases)):
        lines.append(f"    mismatches = mismatches + case_{index:03d}();")
    lines.append("    print(mismatches);")
    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def write_or_check(path: pathlib.Path, content: str, check: bool) -> bool:
    if check:
        if not path.is_file():
            print(f"missing {path}")
            return False
        current = path.read_text(encoding="utf-8")
        if current != content:
            print(f"stale {path}")
            return False
        return True
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(content)
    print(f"wrote {path}")
    return True


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ucd-dir", type=pathlib.Path, default=None)
    parser.add_argument("--download", action="store_true")
    parser.add_argument("--fixtures", action="store_true")
    parser.add_argument("--check", action="store_true")
    parser.add_argument(
        "--out",
        type=pathlib.Path,
        default=pathlib.Path("std/core/unicode_width.ae"),
    )
    parser.add_argument(
        "--fixture-dir", type=pathlib.Path, default=pathlib.Path("tests/run")
    )
    args = parser.parse_args()

    ucd_dir = args.ucd_dir
    if ucd_dir is None:
        ucd_dir = pathlib.Path(tempfile.gettempdir()) / f"ae-ucd-{UCD_VERSION}"
    if args.download:
        download_ucd(ucd_dir)
    version = check_versions(ucd_dir)
    segments = load_property_segments(ucd_dir)
    source, page_patterns, page_functions = render_ae(version, segments)
    ok = write_or_check(args.out, source, args.check)
    print(
        f"Unicode {version}: {len(segments)} property segments, "
        f"{sum(1 for segment in segments if segment[2])} non-default, "
        f"{page_patterns} page patterns ({page_functions} emitted)"
    )

    if args.fixtures:
        cases = parse_grapheme_test(ucd_dir / "auxiliary/GraphemeBreakTest.txt")
        fixture = render_fixture(version, cases)
        ok = write_or_check(
            args.fixture_dir / "unicode_uax29_cases.ae", fixture, args.check
        ) and ok
        expected = "0\n"
        ok = write_or_check(
            args.fixture_dir / "unicode_uax29_cases.stdout", expected, args.check
        ) and ok
        print(f"GraphemeBreakTest: {len(cases)} cases")

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
