## What changed

## Why

## Checks

- [ ] `cargo test --workspace --locked` passes
- [ ] `python scripts/verify_generated_c.py` passes (add `--sanitize` on Linux)
- [ ] Generated C is byte-identical unless this change intends to alter it
- [ ] The owning `spec/` chapter and its conformance case are updated if language behavior changed (`python scripts/spec_coverage.py --check`)
- [ ] CLI behavior changes are covered by `python scripts/verify_cli_features.py`
- [ ] An ADR is added under `docs/adr/` if this is a long-term design decision
