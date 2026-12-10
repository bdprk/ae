# Run programs

`ae run` compiles a source file and executes it, with a development build by
default, an optimized build with `--release`, and the interpreter with
`--interp`. All three answer the same program output.

## Sub-features

- `run-dev` compiles at the development profile and prints the program's stdout.
- `run-release` compiles with `--release` and prints the same stdout.
- `run-interp` runs the interpreter and prints the same stdout.
- `run-args` forwards arguments after `--` to the program's `args()`.
- `run-exit` returns the program's exit status.

## How to get to it (user POV)

- Run `ae run <source.ae>` in a terminal.
- Add `--release` for the optimized build, or `--interp` for the interpreter.
- Put program arguments after `--`: `ae run <source.ae> -- alpha beta`.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- `$WORK/hello.ae` contains:

  ```ae
  fn main() {
      print("hello, ae");
      print(6 * 7);
  }
  ```

- `$WORK/args.ae` prints `len(args())` and `args()[1]`.

- **Development run.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/run-programs/dev" -- run "$WORK/hello.ae"`.
  Exit code `0`; stdout is `hello, ae` then `42` (LF-normalized); stderr is empty.
- **Release run.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/run-programs/release" -- run "$WORK/hello.ae" --release`.
  Exit code `0`; stdout equals the development run's stdout.
- **Interpreter run.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/run-programs/interp" -- run "$WORK/hello.ae" --interp`.
  Exit code `0`; stdout equals the development run's stdout.
- **Arguments.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/run-programs/args" -- run "$WORK/args.ae" -- alpha beta`.
  Exit code `0`; stdout reports `3` arguments and `alpha`.
- **Program exit status.** Run a program whose `main` calls `exit(7)`; the
  captured `exit.txt` is `7`.

## Gotchas

- `ae run` defaults to `-O0`; use `--release` for `-O3 -s`. A perf claim needs `--release`.
- `--interp` refuses network builtins; use the compiled path for socket programs.
- `--pure` and `--interp` cannot be combined (the CLI rejects the pair).
- Windows console output may contain CRLF; normalize before comparing.
- `args()` includes `argv[0]`, so the count includes the program itself.
