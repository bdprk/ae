# `spec/` — the AE 1.0 language specification

Each file is one chapter of the 1.0 book (roadmap §3.1): `types`, `generics`,
`patterns`, `closures`, `errors`, `concurrency`, `unsafe`, `modules`,
`methods_and_traits`, `stdlib`, `cli`, `manifest`, `lockfile`, `stability`,
`destructors`, `diagnostics`. A chapter holds normative rules plus the evidence
that pins them; `spec/stability.md` is the compatibility promise itself.

## Rule ids and conformance cases

Roadmap S2 requires that every rule name a conformance case and every case name
a rule. Both directions are checked mechanically by
`scripts/spec_coverage.py`:

* a **rule** is a normative line in a chapter that ends with a tag
  `[R:<chapter>.<slug>]`; ids are unique across `spec/`;
* a **case** is a fixture under `tests/{run,ui,types,resolve,hir}` whose leading
  `//` comment block carries `// covers: R:<chapter>.<slug>` (several ids may
  share one line, and several cases may pin one rule).

```
python scripts/spec_coverage.py          # report
python scripts/spec_coverage.py --check  # exit 1 when either list is non-empty
python scripts/spec_coverage.py --json   # machine-readable
```

Untagged text and fixtures are ignored: the corpus predates the convention, so
the report counts only what has been annotated. The S2 exit gate is both lists
empty, and CI runs `--check`.

## Status

The convention is live as of Slice 200. `spec/closures.md` is the first
annotated chapter (5 rules, all paired with `tests/ui` fixtures). The remaining
chapters are prose-only: they describe implemented behaviour but carry no rule
ids yet, so the report is honest about the gap instead of hiding it. Backfilling
means, per chapter, tagging the normative bullets and pointing each at the
fixture that would fail if the rule changed — `tests/ui` for rejections,
`tests/run` for accepted behaviour, `tests/types` for a pinned type dump.
