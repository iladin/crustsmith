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
       CONFIGURATION SECTION.
       OBJECT-COMPUTER. X86-64.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT WS-FIL-EMT45 ASSIGN TO "COBRAND-00000042-22.DAT".
       ...
       WORKING-STORAGE SECTION.
            01 WS-NUM-ADN46 PIC S9(4) PACKED-DECIMAL VALUE -4777.
               88 WS-CND-YQU87 VALUE 0 THRU 4.
            01 WS-GRP-PWF98.
               05 WS-ROW-XRH48 OCCURS 4 TIMES.
                  10 WS-ARR-UUV99-ITEM PIC 9(4).
                  10 FILLER PIC X(5).
       ...
       PROCEDURE DIVISION.
        MAIN-SECT SECTION.
            PERFORM VARYING WS-SUB-KZK88 FROM 1 BY 2 UNTIL WS-SUB-KZK88
                    > 4
                SET WS-CND-YQU87 TO TRUE
            END-PERFORM
            ...
            PERFORM UNTIL WS-CTR-EPB21 > 2
                PERFORM P01-LOGIC
                ...
                ADD 1 TO WS-CTR-EPB21
            END-PERFORM
            ...
        S01-SECT SECTION.
        P01-LOGIC.
            EVALUATE WS-NUM-CJH45
                WHEN 0
                    MOVE "RECORD" TO WS-TXT-XLF3
                WHEN OTHER
                    MOVE WS-TXT-XLF3 TO WS-TXT-XLF3
            END-EVALUATE
            ...
        P02-EXIT.
            EXIT.
            ...
        PROGRAM-DONE SECTION.
            STOP RUN.
```

The complete 186-line program this excerpt came from:
[examples/sample.cbl](examples/sample.cbl) — names, data, and logic are all machine-generated
from the seed (the word bank keeps a payroll/accounts-receivable flavor: `CUSTOMER`, `ORDER`,
`PAYMENT`, …).

**Determinism, verified:**

```console
$ crustsmith --seed 42 | sha256sum
603a95c018ecbd40...    # run twice: byte-identical output, every time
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
| **IDENTIFICATION** | `PROGRAM-ID` (with `IS RECURSIVE PROGRAM` on called programs), seed-stamped comment; several programs per file, each closed by `END PROGRAM` |
| **ENVIRONMENT** | `CONFIGURATION SECTION` (`SOURCE-COMPUTER`, `OBJECT-COMPUTER`, `SPECIAL-NAMES` with a `CLASS` name), `FILE-CONTROL`, `SELECT … ASSIGN` (for the I/O file, sort file, and sort in/out files) |
| **DATA** | numeric & alphanumeric `PIC` clauses, `VALUE` with literals, figurative constants (`ZERO(S)`, `SPACE(S)`, `LOW-VALUE(S)`, `QUOTE(S)`) and `ALL "x"`, `VALUE ZEROS` on a group, `OCCURS` tables (on an item or on a group), `REDEFINES` of an item and of a whole record, record pairs with several `FILLER`s, level-88 condition names, `USAGE PACKED-DECIMAL`, `BINARY`, `COMP-5`, `BINARY-CHAR/SHORT/LONG/DOUBLE`, `LINKAGE SECTION` |
| **PROCEDURE** | `SECTION`s and paragraphs, `EXIT` paragraphs · `MOVE` (elementary, group, figurative) · `ADD`/`SUBTRACT`/`MULTIPLY`/`DIVIDE` (`GIVING`/`REMAINDER`) · `COMPUTE` · `IF`/`ELSE` (incl. class conditions) · `PERFORM` (paragraph, section, `THRU`, `VARYING … UNTIL`, `UNTIL`) · `GO TO` · `CALL "literal" USING` (`BY REFERENCE`, implied or written, and `BY CONTENT`) · `PROCEDURE DIVISION USING` · `GOBACK` / `EXIT PROGRAM` / `STOP RUN` · `DISPLAY` · `EVALUATE`/`WHEN`/`WHEN OTHER` · `STRING`/`UNSTRING` (`DELIMITED BY` variants) · `INSPECT … TALLYING` · `SET … TO TRUE` · `OPEN`/`READ … AT END`/`WRITE`/`CLOSE` · `SORT … USING … GIVING` |

Source is upper case by default, and lower or mixed case in some programs (string literals keep
their case).

Every `GO TO` jumps forward to its own paragraph's `EXIT` paragraph, and such a paragraph is
always `PERFORM`ed `THRU` its exit, so control flow stays acyclic. A called program only writes
the caller's variables it receives, and never a loop counter or subscript.

The 2026-12-11 COBOL feature audit's list of forms that every studied corpus uses
([issue #1](https://github.com/iladin/crustsmith/issues/1)) is checked by the
`audit_tier1_forms_are_generated` unit test.

`--std <dialect>` (on both `crustsmith` and `crustsmith-fuzz`) restricts the generator to that
dialect and forwards `-std=<dialect>` to `cobc`, so programs can be verified against `cobol85`,
`cobol2002`, or `cobol2014` instead of GnuCOBOL's most permissive mode. `cobol85` gets no
`BINARY-CHAR`-style usages, `RECURSIVE` or `GOBACK`; no ISO dialect gets `COMP-5`.

### Known compiler bugs

Some valid forms crash a released compiler. crustsmith leaves them out unless you pass
`--known-bugs`, so a fuzz run on a stock toolchain stays green:

| Bug | Reproducer |
|---|---|
| GnuCOBOL 3.1.2: after a `CALL` to an `IS INITIAL` program in the same source file, the caller's next `COMPUTE` dies with SIGSEGV (two source files work) | [`tools/repro/initial-compute.cbl`](tools/repro/initial-compute.cbl) |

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
| …under `cobol85` | `crustsmith-fuzz 150 1000 --std cobol85` | **150/150** |
| …under `cobol2002` | `crustsmith-fuzz 150 1000 --std cobol2002` | **150/150** |
| …under `cobol2014` | `crustsmith-fuzz 150 1000 --std cobol2014` | **150/150** |
| Unit tests (determinism, validity, line length, dialects, audit forms) | `cargo test --lib` | **14/14** |
| CI on every push | `.github/workflows/ci.yml` | build + tests + 1000-seed check + GnuCOBOL fuzz (default, cobol85, cobol2002) |

The end-to-end rows were rerun on Linux (GnuCOBOL 3.1.2) for the audit forms.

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
│   ├── difftest.py     # differential structural comparison vs cobsmith
│   └── repro/          # reproducers for compiler bugs crustsmith found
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
- [x] `CALL` with `LINKAGE`/`USING` (multi-program output), `GOBACK`/`EXIT PROGRAM`, `SECTION`s,
      `GO TO`, `PERFORM THRU`, binary usages, group `OCCURS`/`REDEFINES`/`MOVE`, `SPECIAL-NAMES`,
      lower-case source (the audit's tier 1, issue #1)
- [ ] The audit's next tier: `INITIALIZE`, numeric-edited PICs, `EVALUATE TRUE`, `EXTERNAL`,
      `POINTER`, reference modification, `INDEXED BY`/`OCCURS DEPENDING ON`, `BY VALUE`, …
- [ ] Realism profiles (`--profile`) from the audit's per-corpus distributions
- [ ] `CANCEL`, nested (contained) programs and `IS COMMON`
- [ ] `MERGE`, `RENAMES` (level 66), `STRING`/`UNSTRING` `WITH POINTER`
- [ ] Free-format source (`>>SOURCE FORMAT FREE`)

## License

MIT — see [LICENSE](LICENSE).
