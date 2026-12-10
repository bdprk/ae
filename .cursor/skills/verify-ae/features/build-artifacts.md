# Build artifacts

`ae build` compiles a program to a native executable and reuses a
content-addressed cache: an identical build reports a frontend-cache hit and a
cache hit, and the produced artifact behaves like `ae run`'s output.

## Sub-features

- `build-native` writes the requested executable artifact.
- `build-run` executes the artifact with the program's output.
- `build-cache` reports cache hits on an identical second build.
- `build-stats` shows cache entries through `ae cache stats`.
- `build-refuse-overwrite` rejects an existing output path instead of replacing it.

## How to get to it (user POV)

- Run `ae build <source.ae> -o <output>` in a terminal.
- Inspect caching with `AE_TIMINGS=1 ae build ...` and `ae cache stats`.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- `$WORK/hello.ae` is the accepted program from `run-programs`.
- `AE_CACHE="$WORK/cache"` is set for every build in this feature (a fresh,
  disposable cache directory).

- **Build once.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/build/first" -- build "$WORK/hello.ae" -o "$WORK/hello.exe"`.
  Exit code `0`; `$WORK/hello.exe` exists. Fingerprint it:
  `verify_ae.py artifact --evidence "$EV/build/first" --file "$WORK/hello.exe"`;
  the evidence `artifact.txt` records a positive byte size and sha256.
- **Run the artifact.** Execute `$WORK/hello.exe` directly (not through ae):
  stdout is `hello, ae` then `42`, exit code `0`.
- **Cache hit.** Build the same source to a new output name with timings:
  `AE_TIMINGS=1 verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/build/second" -- build "$WORK/hello.ae" -o "$WORK/hello2.exe"`.
  Exit code `0`; stderr contains `ae frontend-cache: hit` and `ae cache: hit`;
  `hello2.exe` prints the same output.
- **Cache stats.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/build/stats" -- cache stats`;
  stdout contains `entries:` with a count of at least `1`.
- **Overwrite refusal.** Build again to `$WORK/hello.exe`; exit code is
  non-zero and stderr contains `existing files are not overwritten`.

## Gotchas

- `ae build` refuses to overwrite an existing output; use a new `-o` name per build.
- `AE_CACHE` must point at a disposable directory or the cache stats prove
  another run's entries. Keep it under `$WORK`.
- `build` defaults to `-O3 -s`; `--debug` switches to `-O0` and changes the cache key.
- The C compiler (`AE_CC`, default `cc`/gcc) is part of the cache key; changing it invalidates hits.
- Cache stats count entries of the configured `AE_CACHE`, not a global cache.
