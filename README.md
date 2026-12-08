# crustsmith

A random **COBOL** program generator — the csmith idea (csmith generates
random well-formed C to stress compilers; see
[csmith-project/csmith](https://github.com/csmith-project/csmith)), applied
to COBOL. This is a faithful Rust rewrite of
[cobsmith](https://github.com/iladin/cobsmith) (Python), same grammar,
same guarantees, same verification loop.

Every program emitted is:

- complete, syntactically valid COBOL-85 (fixed format, 72-column wrap),
- free of the runtime pitfalls that make random programs useless as tests:
  no division by zero, bounded `PERFORM` loops, read-only loop counters and
  subscripts (never clobbered by random statements), type-consistent `MOVE`s,
  an acyclic PERFORM graph (forward references only),
- fully controlled by its seed, so any failure reproduces exactly.

## Build

```
cargo build --release
```

On Windows the MSVC toolchain needs VS Build Tools; the `*-pc-windows-gnu`
toolchain works out of the box (note: with `default-features = false` on
`rand`, the build avoids `getrandom`, whose build script needs a working
`dlltool`/`as` pair).

## Usage

```text
crustsmith                              # one random program on stdout
crustsmith --seed 7 --statements 60 --check
crustsmith --programs 100 --outdir out/
crustsmith --help
```

Options mirror the Python original: `--seed`, `--statements` (default 40),
`--programs`, `--outdir`, `--no-tables`, `--check` (structural validation:
block balance, every identifier declared, no div-by-zero literal), `--prefix`.

## Fuzz harness

`crustsmith-fuzz` runs the csmith-style end-to-end loop: generate →
structural check → compile with GnuCOBOL → run with a timeout.

```
crustsmith-fuzz [N] [start] --gnucobol <gnuCOBOL-install-root>
# or set GNUCOBOL_ROOT; otherwise `cobc` must be on PATH
```

The generated executables need GnuCOBOL's runtime DLLs, so the harness
prepends `<root>/bin` to `PATH` for both the compile and the run step.

## Verification

Rust toolchain: `stable-x86_64-pc-windows-gnu` (rustc 1.100.1), compiler:
GnuCOBOL 3.1.2.

- **1000/1000** seeds pass structural validation (`--check`).
- **600/600** programs (seeds 1–200, 1001–1400) compiled with GnuCOBOL
  **and ran to exit 0** — zero compile failures, zero run failures,
  zero timeouts.

## Port notes (Python → Rust)

- `random.Random(seed)` (Mersenne Twister) → `StdRng` (ChaCha): streams
  differ, so seed *N* in crustsmith ≠ seed *N* in cobsmith — but each is
  deterministic on its own, which is all reproducibility requires.
- Python's short-circuit `elif parts or rng.random() < 0.5` semantics,
  RNG call ordering, and the weighted statement-choice lists are ported
  statement-for-statement.
- `re.findall(r'"[^"]*"|\S+|\s+', s)` tokenization (72-column wrapper) and
  the `check_program` identifier scan are hand-rolled tokenizers — no regex
  dependency.
- Default seed: `SystemTime ^ pid`, masked to the same 30-bit range as the
  Python original's `random.randrange(1 << 30)`.
- `subprocess.run(..., timeout=...)` → spawn + `recv_timeout` with a kill
  on expiry (shared `Mutex<Option<Child>>`).

## Layout

```
src/lib.rs      generator + structural checker (library)
src/main.rs     CLI
src/bin/fuzz.rs GnuCOBOL compile/run verification harness
```

License: MIT.
