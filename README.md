# crustsmith

A random **COBOL** program generator — the csmith idea (csmith generates
random well-formed C to stress compilers; see
[csmith-project/csmith](https://github.com/csmith-project/csmith)), applied
to COBOL. Started as a Rust rewrite of
[cobsmith](https://github.com/iladin/cobsmith) (Python); it has since grown
into a **superset** of the Python grammar — file I/O, `SORT`, `REDEFINES`,
level-88 condition names, `UNSTRING`, coverage-guided statement weighting,
on-failure minimization, and multi-dialect verification.

Every program emitted is:

- complete, syntactically valid COBOL (fixed format, 72-column wrap),
- free of the runtime pitfalls that make random programs useless as tests:
  no division by zero, bounded `PERFORM` loops, read-only loop counters and
  subscripts (never clobbered by random statements), type-consistent `MOVE`s,
  an acyclic PERFORM graph (forward references only),
- fully controlled by its seed, so any failure reproduces exactly.

## Grammar surface

Statements: `MOVE`, `ADD`/`SUBTRACT`/`MULTIPLY`/`DIVIDE` (with `GIVING` /
`REMAINDER`), `COMPUTE`, `IF`/`ELSE`, `PERFORM` (plain, `VARYING ... UNTIL`,
`times`), `DISPLAY`, `EVALUATE`/`WHEN`/`WHEN OTHER`, `STRING`/`UNSTRING`
(`DELIMITED BY` variants), `INSPECT` (`TALLYING`), `SET ... TO TRUE`
(level-88 condition names), and file operations: `OPEN`/`READ` (`AT END`)/
`WRITE`/`CLOSE`, `SORT ... USING ... GIVING`.

Data division: numeric/alphanumeric `PIC` clauses, `OCCURS` tables with
subscripts, `REDEFINES` groups (numeric view + alphanumeric view, sized to
the real field storage), and level-88 condition names. `USAGE PACKED-DECIMAL`
is emitted in place of the `COMP-3` abbreviation so strict dialects accept it.

## Build

```
cargo build --release
```

On Windows the MSVC toolchain needs VS Build Tools; the `*-pc-windows-gnu`
toolchain works out of the box (with `default-features = false` on `rand`,
the build avoids `getrandom`, whose build script needs `dlltool`/`as`).

## Usage

```text
crustsmith                              # one random program on stdout
crustsmith --seed 7 --statements 60 --check
crustsmith --programs 100 --outdir out/
crustsmith --help
```

Options: `--seed`, `--statements` (default 40), `--programs`, `--outdir`,
`--no-tables`, `--no-files`, `--no-coverage`, `--check` (structural
validation: block balance, every identifier declared, no div-by-zero
literal; exits non-zero on failure), `--prefix`.

## Fuzz harness

`crustsmith-fuzz` runs the csmith-style end-to-end loop: generate →
structural check → compile with GnuCOBOL → run with a timeout.

```
crustsmith-fuzz [N] [start] [--gnucobol <root>] [--std <dialect>]
crustsmith-fuzz --minimize <file.cbl> [--gnucobol <root>] [--std <dialect>]
```

- GnuCOBOL root comes from `--gnucobol`, `$GNUCOBOL_ROOT`, or `cobc` on PATH.
- `--std` is forwarded to `cobc` as `-std=<dialect>` (e.g. `cobol85`,
  `cobol2002`, `cobol2014`; default is GnuCOBOL's most permissive mode).
- **Minimization:** on the first failure a delta-debugger removes statements
  and blocks while the failure mode persists, writing the smallest
  reproducer to `<work>/<pid>.min.cbl`.

The generated executables need GnuCOBOL's runtime DLLs, so the harness
prepends `<root>/bin` to `PATH` for both compile and run.

## Coverage guidance

With coverage weighting on (default), the generator tracks which constructs
it has emitted and biases toward the under-represented ones (`STRING`,
`INSPECT`, `EVALUATE`, file ops), damping the common ones — so a fuzz run
exercises rare corners instead of only `MOVE`/`DISPLAY`. Disable with
`--no-coverage`.

## Verification

Rust `stable-x86_64-pc-windows-gnu`; GnuCOBOL 3.1.2.

- Structural validation: **1000+/1000+** seeds pass (`--check`).
- End-to-end (compile **and** run to exit 0): **300/300** seeds under the
  default dialect; **30/30** each under `cobol85`, `cobol2002`, `cobol2014`.
- Unit tests: `cargo test --lib` (determinism, structural validity, line
  length, and regression guards for the `COMP-3`/`AUTHOR` dialect fixes).
- CI: `.github/workflows/ci.yml` builds, tests, runs a 1000-seed structural
  check, and fuzzes against GnuCOBOL (default + cobol2002). Tagged releases
  (`.github/workflows/release.yml`) ship linux/windows/macos binaries.

## Differential test vs cobsmith (Python)

`tools/difftest.py` runs both generators over the same seed range and
compares aggregate structural statistics (statement mix, block depth,
paragraph count). crustsmith is a superset, so the tool checks that the
cobsmith *core* verbs are still covered and that block depth is comparable —
warning if a core statement type vanishes or depth runs away.

```
python tools/difftest.py --seeds 40 \
    --cobsmith /path/to/cobsmith.py --crustsmith target/release/crustsmith
```

## Port notes (Python → Rust)

- `random.Random(seed)` (Mersenne Twister) → `StdRng` (ChaCha): streams
  differ, so seed *N* in crustsmith ≠ seed *N* in cobsmith — but each is
  deterministic on its own, which is all reproducibility requires.
- Default seed: `SystemTime ^ pid`, masked to a 30-bit range like the
  Python original.
- The 72-column wrapper and `check_program` identifier scan are hand-rolled
  tokenizers — no regex dependency in the library.

## Layout

```
src/lib.rs        generator + structural checker (library)
src/main.rs       CLI
src/bin/fuzz.rs   GnuCOBOL compile/run verification + minimizer
tools/difftest.py differential structural comparison vs cobsmith
```

License: MIT.
