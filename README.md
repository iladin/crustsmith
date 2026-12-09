<p align="center">
  <img src="assets/banner.svg" alt="crustsmith — csmith for COBOL: random, valid, reproducible COBOL program generator" width="100%">
</p>

<p align="center">
  <a href="https://github.com/iladin/crustsmith/actions/workflows/ci.yml"><img src="https://github.com/iladin/crustsmith/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/rust-stable-orange?logo=rust&logoColor=white" alt="Rust stable">
  <img src="https://img.shields.io/badge/verified-300%2F300-seeds-compile-+-run-brightgreen" alt="300/300 seeds verified">
  <img src="https://img.shields.io/badge/dialects-cobol85%2Fcobol2002%2Fcobol2014-blue" alt="COBOL dialects">
  <img src="https://img.shields.io/badge/throughput-~1.5k-programs%2Fs-yellow" alt="throughput">
  <img src="https://img.shields.io/badge/license-MIT-lightgrey" alt="MIT license">
</p>

<p align="center">
  <b>csmith for COBOL.</b> Random, syntactically valid, runtime-sane, seed-reproducible<br>
  COBOL programs — for fuzzing compilers, static analyzers, and parsers that still think in COBOL.
</p>

<p align="center">
  <a href="#what-is-this">What is this?</a> ·
  <a href="#see-it-in-action">See it in action</a> ·
  <a href="#guarantees">Guarantees</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#coverage-guidance">Coverage</a> ·
  <a href="#grammar-surface">Grammar</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#fuzzing--verification">Fuzzing</a> ·
  <a href="#crustsmith-vs-cobsmith">vs cobsmith</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

---

## What is this?

[csmith](https://github.com/csmith-project/csmith) made compiler fuzzing boringly reliable for C:
give it a seed, get back a random but *well-formed* C program, feed it to your compiler, repeat
forever. The programs dodge the trivial failures — no syntax errors, no undefined behavior — so
every seed explores the deep parts of the compiler instead of dying at the parser.

**crustsmith does the same thing for COBOL.** Every program it emits:

- compiles as-is with [GnuCOBOL](https://gnucobol.sourceforge.io/) (fixed format, 72-column wrap),
- runs to exit 0 — no division by zero, no unbounded loops, no out-of-range subscripts,
- is fully determined by its integer seed, so any failure reproduces byte-for-byte.

Why COBOL? Because it refuses to die — an estimated tens of billions of lines are still executing
in production — and yet it has almost no modern fuzzing tooling. The compilers that eat it deserve
better than "throw random bytes at it and hope the parser crashes the same way twice."

crustsmith began as a Rust rewrite of [cobsmith](https://github.com/iladin/cobsmith) (Python) and
has since grown into a **superset** of its grammar: file I/O, `SORT`, `REDEFINES`, level-88
condition names, `STRING`/`UNSTRING`/`INSPECT`, coverage-guided statement weighting, an
on-failure minimizer, and multi-dialect verification.

## See it in action

```console
$ crustsmith --seed 42 --statements 40
```

```cobol
       IDENTIFICATION DIVISION.
       PROGRAM-ID. COBRAND-00000042-22.
      *> crustsmith seed=42
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT WS-FIL-RHM92 ASSIGN TO "COBRAND-00000042-22.DAT".
       ...
       PROCEDURE DIVISION.
            PERFORM UNTIL WS-CTR-TXS38 > 8
                SUBTRACT 2564 FROM WS-NUM-FPW64
                EVALUATE WS-NUM-PEN40
                    WHEN 3225
                        DISPLAY "DETAIL"
                    WHEN OTHER
                        MOVE WS-TXT-QXL25 TO WS-TXT-PKK60
                END-EVALUATE
                ADD 1 TO WS-CTR-TXS38
            END-PERFORM
            UNSTRING WS-TXT-RRV22 DELIMITED BY ALL "R"
                   INTO WS-TXT-PKK60 WS-TXT-RRV22
            END-UNSTRING
            COMPUTE WS-NUM-PEN40 = (WS-NUM-VNV22 / 78).
            IF WS-NUM-FPW64 < 134
                INSPECT WS-TXT-PKK60 TALLYING WS-NUM-FPW64 FOR ALL "B"
                STRING WS-TXT-PKK60 DELIMITED BY SIZE
                       "AMOUNT" DELIMITED BY SIZE
                       INTO WS-TXT-PKK60
                END-STRING
                ...
            END-IF
            ...
            OPEN OUTPUT WS-SIN-SGB72.
            MOVE "PARTS" TO WS-SRIN-MYQ78.
            WRITE WS-SRIN-MYQ78.
            CLOSE WS-SIN-SGB72.
            SORT WS-SRT-CPH76 ASCENDING KEY WS-SRCD-FHP85
                 USING WS-SIN-SGB72 GIVING WS-SOU-WGP21.
            STOP RUN.
```

The complete 212-line program this excerpt came from:
[examples/sample.cbl](examples/sample.cbl) — names, data, and logic are all machine-generated
from the seed (the word bank keeps a payroll/accounts-receivable flavor: `CUSTOMER`, `ORDER`,
`PAYMENT`, …).

**Determinism, verified:**

```console
$ crustsmith --seed 42 | sha256sum
f94b87b326db4a11...    # run twice: byte-identical output, every time
```

## Guarantees

Random generation is easy. Random generation that *survives contact with a real compiler* is the
hard part. crustsmith is built around the failure modes that make random-program fuzzing useless:

| Pitfall that kills naive fuzzing | crustsmith's answer |
|---|---|
| Syntax error on line 1 | Grammar-only emission — every program is valid COBOL |
| Division by zero | Divisors are non-zero literals; `COMPUTE` denominators are guarded |
| Infinite loop | `PERFORM … UNTIL` counters are read-only and bounded |
| Array out-of-bounds | Subscripts are constrained to the `OCCURS` range |
| Type confusion | `MOVE`s are numeric↔numeric, alpha↔alpha; `REDEFINES` groups sized to real storage |
| `GO TO` spaghetti | No `GO TO`; the `PERFORM` graph is acyclic (forward references only) |
| Unreproducible crashes | Every random choice flows from a single `u32` seed |
| Undeclared identifiers | Structural checker (`--check`) validates the program before it ships |

## How it works

<p align="center">
  <img src="assets/pipeline.svg" alt="the crustsmith fuzz loop: seed to generate to structural check to compile to execute, with a fail path through a delta-debugging minimizer back to generation">
</p>

The library (`src/lib.rs`) emits; the harness (`src/bin/fuzz.rs`) verifies. Each seed goes through
**generate → structural check → `cobc` compile → run under timeout**. On failure, a delta-debugging
minimizer strips statements and blocks while the failure mode persists and writes the smallest
reproducer to `<work>/<pid>.min.cbl` — the difference between "the fuzzer found something" and
"the fuzzer found a bug you can file."

## Coverage guidance

<p align="center">
  <img src="assets/coverage.svg" alt="bar chart of statement mix across 200 generated programs: MOVE, PERFORM, DISPLAY, STRING, WRITE, IF/ELSE, OPEN/CLOSE, ADD, EVALUATE, UNSTRING, COMPUTE, READ, SUBTRACT, INSPECT, DIVIDE, MULTIPLY, SORT, SET">
</p>

Naive random generation has a rich-get-richer problem: `MOVE`/`DISPLAY` dominate and rare
constructs starve. crustsmith tracks what it has emitted and biases its statement weights toward
under-represented syntax, so a fuzz run exercises corners instead of re-running the same
`MOVE`. The chart above is a real 200-program sample. Disable with `--no-coverage` for raw mode.

## Grammar surface

| Division | What crustsmith emits |
|---|---|
| **IDENTIFICATION** | `PROGRAM-ID`, seed-stamped comment |
| **ENVIRONMENT** | `FILE-CONTROL`, `SELECT … ASSIGN` (for the I/O file, sort file, and sort in/out files) |
| **DATA** | numeric & alphanumeric `PIC` clauses, `VALUE`, `OCCURS` tables with subscripts, `REDEFINES` groups (numeric view + alphanumeric view), level-88 condition names, `USAGE PACKED-DECIMAL` |
| **PROCEDURE** | `MOVE` · `ADD`/`SUBTRACT`/`MULTIPLY`/`DIVIDE` (`GIVING`/`REMAINDER`) · `COMPUTE` · `IF`/`ELSE` · `PERFORM` (plain, `VARYING … UNTIL`, `times`) · `DISPLAY` · `EVALUATE`/`WHEN`/`WHEN OTHER` · `STRING`/`UNSTRING` (`DELIMITED BY` variants) · `INSPECT … TALLYING` · `SET … TO TRUE` · `OPEN`/`READ … AT END`/`WRITE`/`CLOSE` · `SORT … USING … GIVING` |

`--std <dialect>` forwards `-std=<dialect>` to `cobc`, so programs can be verified against
`cobol85`, `cobol2002`, or `cobol2014` instead of GnuCOBOL's most permissive mode.

## Quick start

### Build

```console
$ cargo build --release
```

One dependency (`rand`, with default features off). On Windows the MSVC toolchain needs VS Build
Tools; the `*-pc-windows-gnu` toolchain works out of the box.

### Generate, check, fuzz

```console
$ target/release/crustsmith --seed 7 --statements 60 --check   # one program, structurally validated
$ target/release/crustsmith --programs 1000 --outdir out/      # a corpus
$ target/release/crustsmith-fuzz 300                           # generate → compile → run, 300 seeds
$ target/release/crustsmith-fuzz 300 --std cobol2002           # ...against a strict dialect
$ target/release/crustsmith-fuzz --minimize suspicious.cbl     # shrink a reproducer
```

The harness needs GnuCOBOL: found via `--gnucobol <root>`, `$GNUCOBOL_ROOT`, or `cobc` on `PATH`.
Generated executables need GnuCOBOL's runtime DLLs, which the harness adds to `PATH` itself.

## Fuzzing & verification

Verified with GnuCOBOL 3.1.2 on Rust `stable-x86_64-pc-windows-gnu`:

| Check | Command | Result |
|---|---|---|
| Structural validation | `crustsmith --check` over 1000 seeds | **1000/1000** |
| End-to-end (compile **and** run to exit 0) | `crustsmith-fuzz 300` | **300/300** |
| …under `cobol85` | `crustsmith-fuzz 30 --std cobol85` | **30/30** |
| …under `cobol2002` | `crustsmith-fuzz 30 --std cobol2002` | **30/30** |
| …under `cobol2014` | `crustsmith-fuzz 30 --std cobol2014` | **30/30** |
| Unit tests (determinism, validity, line length, dialect regressions) | `cargo test --lib` | **8/8** |
| CI on every push | `.github/workflows/ci.yml` | build + tests + 1000-seed check + GnuCOBOL fuzz (default & cobol2002) |

Tagged releases (`.github/workflows/release.yml`) ship linux/windows/macos binaries of
`crustsmith` and `crustsmith-fuzz`.

**Differential testing.** `tools/difftest.py` runs crustsmith and the Python cobsmith over the same
seed range and compares aggregate structure (statement mix, block depth, paragraph count). Since
crustsmith is a superset, it checks that cobsmith's *core* verbs are still covered and that block
depth is comparable — warning if a core statement type vanishes:

```console
$ python tools/difftest.py --seeds 40 \
    --cobsmith /path/to/cobsmith.py --crustsmith target/release/crustsmith
```

## crustsmith vs cobsmith

| | [cobsmith](https://github.com/iladin/cobsmith) (Python) | crustsmith (Rust) |
|---|---|---|
| Runtime | Python 3, no dependencies | single binary, one crate (`rand`) |
| Grammar | COBOL-85 core | **superset**: + file I/O, `SORT`, `REDEFINES`, level-88, `STRING`/`UNSTRING`, `INSPECT` |
| Coverage guidance | — | ✓ weighted statement mix |
| Failure minimizer | — | ✓ delta-debugging |
| Dialect verification | — | ✓ `--std cobol85/2002/2014` |
| Structural checker | ✓ | ✓ (extended: files, conditions, REDEFINES storage) |
| PRNG | Mersenne Twister | ChaCha (`StdRng`) |
| Reproducibility | seed → same program | seed → same program *(seeds are per-tool: seed N here ≠ seed N in cobsmith)* |

## Why not just throw random bytes at a compiler?

Because the parser dies on byte one and the fuzzing stops there. The bugs worth finding live
deeper — code generation, storage layout, runtime I/O, the sort merger — and reaching them
requires programs that are *boringly valid* on the surface. crustsmith spends its entire budget
making programs that a human COBOL programmer would recognize as plausible, so every seed pushes
deep into the compiler. (There's also the small matter of symmetry: COBOL is the language of
business, and business has enough COBOL. Testing it with anything less than a COBOL generator
feels un-COBOL-like.)

## Development

```text
crustsmith/
├── src/
│   ├── lib.rs          # generator + structural checker (library)
│   ├── main.rs         # crustsmith CLI
│   └── bin/fuzz.rs     # crustsmith-fuzz: GnuCOBOL harness + minimizer
├── tools/
│   └── difftest.py     # differential structural comparison vs cobsmith
├── examples/
│   └── sample.cbl      # a real generated program (seed 42)
├── assets/             # README artwork
└── .github/workflows/
    ├── ci.yml          # build + unit tests + 1000-seed check + GnuCOBOL fuzz
    └── release.yml     # tagged releases: linux/windows/macos binaries
```

```console
$ cargo test --lib                 # unit tests
$ cargo build --release            # optimized build
```

Port notes (Python → Rust): the PRNG streams differ by design (Mersenne Twister vs ChaCha), so
seeds are not cross-compatible between the two tools — each is deterministic on its own, which is
all reproducibility requires. The 72-column wrapper and the `--check` identifier scan are
hand-rolled tokenizers; there is no regex dependency in the library.

## Roadmap

- [x] File I/O (`FD`/`SELECT`, `OPEN`/`READ`/`WRITE`/`CLOSE`), `SORT`, `REDEFINES`, level-88,
      `STRING`/`UNSTRING`, `INSPECT`
- [x] Coverage-guided weighting, delta-debugging minimizer, multi-dialect verification
- [ ] `CALL` / `CANCEL` (cross-program invocation — needs multi-program output)
- [ ] `MERGE`, `RENAMES` (level 66), `STRING`/`UNSTRING` `WITH POINTER`
- [ ] Free-format source (`>>SOURCE FORMAT FREE`)

## License

MIT — see [LICENSE](LICENSE).
