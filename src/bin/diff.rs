//! Differential fuzzing: one crustsmith program, several COBOL compilers.
//!
//! For every seed and every compiler under test, crustsmith generates a
//! program within what that compiler accepts (its compat profile), GnuCOBOL
//! compiles and runs it as the reference, the compiler under test compiles
//! and runs the same text, and the two outputs are compared.
//!
//! Usage:
//!   crustsmith-diff [N] [start] --compilers gcobol,cobol2rust,ferrobol,ourobol
//!                   [--cobc PATH] [--gcobol PATH] [--cobol2rust PATH/cobol2rust.py]
//!                   [--python PATH] [--rustc PATH] [--ferrobol PATH]
//!                   [--ourobol DIR] [--cc PATH]
//!                   [--work DIR] [--no-minimize] [--min-budget N] [--known-bugs]
//!
//! Outcomes, per compiler and seed:
//!   same       output matches GnuCOBOL's
//!   DIFF       compiled and ran, but printed something else          (bug)
//!   CRASH      compiled, then exited non-zero or timed out            (bug)
//!   BROKEN     a translator wrote code its own back end can't build   (bug)
//!   REJECT     refused the program: a bug for gcobol, and "not supported
//!              yet" for the subset compilers (cobol2rust, ferrobol,
//!              ourobol)
//!   skip       GnuCOBOL itself failed on the program (crustsmith's problem;
//!              crustsmith-fuzz catches those)
//!
//! Output is compared line by line with trailing blanks removed. The first
//! failing program per compiler and outcome is shrunk statement by statement
//! (while it keeps failing the same way) and kept, with both outputs, under
//! the work directory. Exit status is 1 if any bug outcome was seen.
//!
//! One program, as an interestingness test for a reducer such as cobreduce:
//!   crustsmith-diff --judge prog.cbl --compiler C --save-sig FILE   (record)
//!   crustsmith-diff --judge prog.cbl --compiler C --same-sig FILE   (test)
//! The signature is the outcome kind and the shape of its first line
//! (digit runs -> 9, letter runs -> A, positions dropped), so a reduction
//! cannot drift onto a different bug. --same-sig exits 0 when the program
//! still fails that way, 1 when not. GnuCOBOL runs with -debug here, so an
//! out-of-range subscript is a skip rather than a "difference".

use crustsmith::exec::{run_with_timeout, Ran};
use crustsmith::reduce::minimize;
use crustsmith::{check_program, Feature, Profile};
use rand::{Rng, SeedableRng};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const COMPILE_SECS: u64 = 120;

/// Bugs crustsmith-diff found, with a reproducer each under
/// tools/repro/. `--known-bugs` generates the forms that trigger them again.
pub const KNOWN_BUGS: &[(&str, &str, &str)] = &[
    ("gcobol 15.2", "SIGSEGV in a caller's COMPUTE ... ON SIZE ERROR after the called program took ON SIZE ERROR", "gcobol-size-error-after-call.cbl"),
    ("gcobol 15.2", "SIGSEGV in DIVIDE ... REMAINDER into a LINKAGE SECTION item", "gcobol-remainder-linkage.cbl"),
    ("gcobol 15.2", "rejects the class condition `x IS NOT class-name`", "gcobol-is-not-class.cbl"),
    ("gcobol 15.2", "SIGSEGV in a COMPUTE ... ON SIZE ERROR that runs before the first one in the source has", "gcobol-size-error-order.cbl"),
    ("gcobol 15.2", "subtracting a product with a compound factor (B - X * Y * Z) gives 0 or 1", "gcobol-product-subtraction.cbl"),
    ("gcobol 15.2", "DIVIDE ... REMAINDER with a negative dividend: SIZE ERROR and remainder 0", "gcobol-remainder-negative.cbl"),
    ("gcobol 15.2, 16", "MOVE A(off:) TO B, B as long as A, reads past the end of A", "gcobol-refmod-tail.cbl"),
    ("ferrobol main", "packed VALUE digits, MOVE truncation, + sign and trailing spaces on DISPLAY (not gated)", "ferrobol-display-and-move.cbl"),
];
const RUN_SECS: u64 = 15;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
enum Compiler {
    GnuCobol,
    Gcobol,
    Cobol2Rust,
    Ferrobol,
    Ourobol,
}

impl Compiler {
    fn parse(s: &str) -> Option<Compiler> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gnucobol" | "cobc" => Some(Compiler::GnuCobol),
            "gcobol" => Some(Compiler::Gcobol),
            "cobol2rust" => Some(Compiler::Cobol2Rust),
            "ferrobol" => Some(Compiler::Ferrobol),
            "ourobol" => Some(Compiler::Ourobol),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Compiler::GnuCobol => "gnucobol",
            Compiler::Gcobol => "gcobol",
            Compiler::Cobol2Rust => "cobol2rust",
            Compiler::Ferrobol => "ferrobol",
            Compiler::Ourobol => "ourobol",
        }
    }
    /// Full compilers must accept every program crustsmith writes for them;
    /// subset compilers may reject what they have not implemented yet.
    fn is_subset(self) -> bool {
        matches!(self, Compiler::Cobol2Rust | Compiler::Ferrobol | Compiler::Ourobol)
    }
    /// What crustsmith writes for this compiler. Without `known_bugs`, forms
    /// that hit a reported bug (KNOWN_BUGS in this file) are left out, so a
    /// run on stock toolchains is green unless something new turns up.
    fn profile(self, known_bugs: bool) -> Profile {
        match self {
            Compiler::GnuCobol => Profile::default(),
            Compiler::Gcobol if known_bugs => Profile::default(),
            Compiler::Gcobol => Profile {
                omit: vec![
                    Feature::Calls,
                    Feature::ClassNames,
                    Feature::SizeErrorOrder,
                    Feature::ProductSubtraction,
                    Feature::Remainder,
                    Feature::RefModTail,
                ],
                ..Profile::default()
            },
            Compiler::Cobol2Rust => Profile::compat("cobol2rust").unwrap(),
            Compiler::Ferrobol => Profile::compat("ferrobol").unwrap(),
            Compiler::Ourobol => Profile::compat("ourobol").unwrap(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Outcome {
    Same,
    Diff(String),
    Crash(String),
    Broken(String),
    Reject(String),
    Skip(String),
}

impl Outcome {
    fn kind(&self) -> &'static str {
        match self {
            Outcome::Same => "same",
            Outcome::Diff(_) => "DIFF",
            Outcome::Crash(_) => "CRASH",
            Outcome::Broken(_) => "BROKEN",
            Outcome::Reject(_) => "REJECT",
            Outcome::Skip(_) => "skip",
        }
    }
    fn detail(&self) -> &str {
        match self {
            Outcome::Same => "",
            Outcome::Diff(d) | Outcome::Crash(d) | Outcome::Broken(d) | Outcome::Reject(d) | Outcome::Skip(d) => d,
        }
    }
    fn is_bug(&self, c: Compiler) -> bool {
        match self {
            Outcome::Diff(_) | Outcome::Crash(_) | Outcome::Broken(_) => true,
            Outcome::Reject(_) => !c.is_subset(),
            _ => false,
        }
    }
}

struct Tools {
    cobc: String,
    gcobol: String,
    cobol2rust: Option<String>,
    python: String,
    rustc: String,
    ferrobol: String,
    /// ourobol's checkout: build/ouro (run `make` there first) and rt/
    ourobol: Option<PathBuf>,
    cc: String,
    cobc_flags: Vec<String>,
}

/// A program's run: what it printed, or why it did not get that far.
enum Run {
    Ok(Ran),
    Rejected(String),
    Broken(String),
}

struct Harness {
    tools: Tools,
    work: PathBuf,
    counter: std::cell::Cell<u64>,
}

fn first_lines(s: &str, n: usize) -> String {
    let v: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).take(n).collect();
    v.join(" | ")
}

/// Line-by-line text with trailing blanks dropped (and CR, and trailing
/// empty lines), so `DISPLAY` padding conventions do not count as a diff.
fn normalize(b: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(b);
    let mut v: Vec<String> = s.lines().map(|l| l.trim_end_matches([' ', '\r']).to_string()).collect();
    while v.last().map(|l| l.is_empty()).unwrap_or(false) {
        v.pop();
    }
    v
}

impl Harness {
    fn fresh_dir(&self, label: &str) -> PathBuf {
        let k = self.counter.get() + 1;
        self.counter.set(k);
        let d = self.work.join(format!("{}-{}", label, k));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("cannot create scratch dir");
        d
    }

    fn cmd(&self, prog: &str, dir: &Path) -> Command {
        let mut c = Command::new(prog);
        c.current_dir(dir);
        c
    }

    fn run_exe(&self, dir: &Path, exe: &Path) -> Run {
        // run in a subdirectory so files the program writes start fresh
        let rd = dir.join("run");
        std::fs::create_dir_all(&rd).ok();
        let mut c = Command::new(exe);
        c.current_dir(&rd);
        match run_with_timeout(&mut c, Duration::from_secs(RUN_SECS)) {
            Ok(r) => Run::Ok(r),
            Err(e) => Run::Broken(format!("cannot start {}: {}", exe.display(), e)),
        }
    }

    fn compile_with(&self, mut c: Command, what: &str) -> Result<(), String> {
        match run_with_timeout(&mut c, Duration::from_secs(COMPILE_SECS)) {
            Ok(r) if r.success() => Ok(()),
            Ok(r) if r.timed_out() => Err(format!("{} timed out", what)),
            Ok(r) => Err(first_lines(&format!("{}{}", r.stderr_text(), r.stdout_text()), 3)),
            Err(e) => Err(format!("cannot run {}: {}", what, e)),
        }
    }

    /// Compile and run `text` with `c`, then delete the scratch directory.
    fn build_and_run(&self, c: Compiler, text: &str) -> Run {
        let dir = self.fresh_dir(c.name());
        let r = self.build_and_run_in(c, text, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        r
    }

    fn build_and_run_in(&self, c: Compiler, text: &str, dir: &Path) -> Run {
        let dir = dir.to_path_buf();
        let src = dir.join("prog.cbl");
        std::fs::write(&src, text).expect("write prog.cbl");
        let exe = dir.join("prog.exe");
        match c {
            Compiler::GnuCobol => {
                let mut k = self.cmd(&self.tools.cobc, &dir);
                k.args(&self.tools.cobc_flags).arg("-x").arg("-o").arg(&exe).arg(&src);
                if let Err(e) = self.compile_with(k, "cobc") {
                    return Run::Rejected(e);
                }
                self.run_exe(&dir, &exe)
            }
            Compiler::Gcobol => {
                let mut k = self.cmd(&self.tools.gcobol, &dir);
                k.arg("-o").arg(&exe).arg(&src);
                if let Err(e) = self.compile_with(k, "gcobol") {
                    return Run::Rejected(e);
                }
                self.run_exe(&dir, &exe)
            }
            Compiler::Cobol2Rust => {
                let script = self.tools.cobol2rust.as_ref().expect("checked in main");
                let rs = dir.join("prog.rs");
                let mut k = self.cmd(&self.tools.python, &dir);
                k.arg("-I").arg(script).arg(&src).arg("-o").arg(&rs);
                if let Err(e) = self.compile_with(k, "cobol2rust") {
                    return Run::Rejected(e);
                }
                let mut r = self.cmd(&self.tools.rustc, &dir);
                r.arg("-C").arg("opt-level=1").arg("-o").arg(&exe).arg(&rs);
                if let Err(e) = self.compile_with(r, "rustc") {
                    return Run::Broken(format!("generated Rust does not build: {}", e));
                }
                self.run_exe(&dir, &exe)
            }
            Compiler::Ferrobol => {
                // ferrobol compiles to bytecode and runs it on its VM in one
                // step; "compiled <PROGRAM> (...)" on stderr marks a good parse
                let rd = dir.join("run");
                std::fs::create_dir_all(&rd).ok();
                let mut k = self.cmd(&self.tools.ferrobol, &rd);
                k.arg(&src);
                match run_with_timeout(&mut k, Duration::from_secs(RUN_SECS)) {
                    Ok(r) => {
                        let compiled = r.stderr_text().lines().any(|l| l.starts_with("compiled "));
                        if !compiled && !r.timed_out() {
                            Run::Rejected(first_lines(&r.stderr_text(), 2))
                        } else {
                            let mut r = r;
                            // drop the banner so stderr holds only the program's own
                            let e: Vec<&str> = std::str::from_utf8(&r.stderr)
                                .unwrap_or("")
                                .lines()
                                .filter(|l| !l.starts_with("compiled "))
                                .collect();
                            r.stderr = e.join("\n").into_bytes();
                            Run::Ok(r)
                        }
                    }
                    Err(e) => Run::Broken(format!("cannot run ferrobol: {}", e)),
                }
            }
            Compiler::Ourobol => {
                // ourobol reads ouro-in.cob and writes ouro-out.c in its
                // working directory; cc builds that against rt/ouro.h
                let root = self.tools.ourobol.as_ref().expect("checked in main");
                std::fs::write(dir.join("ouro-in.cob"), text).expect("write ouro-in.cob");
                let k = self.cmd(&root.join("build").join("ouro").to_string_lossy(), &dir);
                if let Err(e) = self.compile_with(k, "ourobol") {
                    return Run::Rejected(e);
                }
                let mut k = self.cmd(&self.tools.cc, &dir);
                k.arg("-O1").arg("-w").arg("-I").arg(root.join("rt")).arg("-o").arg(&exe).arg(dir.join("ouro-out.c"));
                if let Err(e) = self.compile_with(k, "cc") {
                    return Run::Broken(format!("generated C does not build: {}", e));
                }
                self.run_exe(&dir, &exe)
            }
        }
    }

    fn reference(&self, text: &str, cache: &mut HashMap<String, Result<Vec<String>, String>>) -> Result<Vec<String>, String> {
        if let Some(r) = cache.get(text) {
            return r.clone();
        }
        let r = match self.build_and_run(Compiler::GnuCobol, text) {
            Run::Ok(r) if r.success() => Ok(normalize(&r.stdout)),
            Run::Ok(r) => Err(format!("GnuCOBOL run: {} {}", r.describe(), first_lines(&r.stderr_text(), 1))),
            Run::Rejected(e) | Run::Broken(e) => Err(format!("GnuCOBOL compile: {}", e)),
        };
        cache.insert(text.to_string(), r.clone());
        r
    }

    fn judge(&self, c: Compiler, text: &str, cache: &mut HashMap<String, Result<Vec<String>, String>>) -> Outcome {
        if let Some(e) = check_program(text) {
            return Outcome::Skip(format!("structural: {}", e));
        }
        let want = match self.reference(text, cache) {
            Ok(w) => w,
            Err(e) => return Outcome::Skip(e),
        };
        match self.build_and_run(c, text) {
            Run::Rejected(e) => Outcome::Reject(e),
            Run::Broken(e) => Outcome::Broken(e),
            Run::Ok(r) if !r.success() => {
                Outcome::Crash(format!("{} {}", r.describe(), first_lines(&r.stderr_text(), 2)))
            }
            Run::Ok(r) => {
                let got = normalize(&r.stdout);
                if got == want {
                    return Outcome::Same;
                }
                let n = want.len().max(got.len());
                let i = (0..n).find(|&i| want.get(i) != got.get(i)).unwrap_or(0);
                Outcome::Diff(format!(
                    "line {}: gnucobol {:?}, {} {:?}",
                    i + 1,
                    want.get(i).map(|s| s.as_str()).unwrap_or("<end>"),
                    c.name(),
                    got.get(i).map(|s| s.as_str()).unwrap_or("<end>")
                ))
            }
        }
    }
}

/// "parse error: line 15: ..." and "prog.cbl:111:63:" -> without the numbers,
/// so the same unsupported form counts once.
fn strip_positions(s: &str) -> String {
    let mut out = String::new();
    let mut prev_digit = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !prev_digit {
                out.push('N');
            }
            prev_digit = true;
        } else {
            prev_digit = false;
            out.push(ch);
        }
    }
    out
}

/// Digit runs -> 9, letter runs -> A: the shape of a symptom, for --same-sig.
fn shape(s: &str) -> String {
    let mut out = String::new();
    let mut last = ' ';
    for ch in s.chars() {
        let c = if ch.is_ascii_digit() {
            '9'
        } else if ch.is_alphabetic() {
            'A'
        } else {
            ch
        };
        if (c == '9' || c == 'A') && c == last {
            continue;
        }
        out.push(c);
        last = c;
    }
    out
}

/// An outcome's signature: its kind and the shape of its first detail line,
/// without the "line N:" a DIFF starts with (that moves while reducing).
fn signature(o: &Outcome) -> String {
    let d = o.detail();
    let d = match (o, d.find(": ")) {
        (Outcome::Diff(_), Some(i)) if d.starts_with("line ") => &d[i + 2..],
        _ => d,
    };
    let first = d.split(" | ").next().unwrap_or("");
    format!("{} {}", o.kind(), shape(first))
}

fn same_kind(a: &Outcome, b: &Outcome) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

fn usage() -> ! {
    eprintln!(
        "usage: crustsmith-diff [N] [start] --compilers gcobol,cobol2rust,ferrobol,ourobol\n\
         \x20      [--cobc PATH] [--gcobol PATH] [--cobol2rust PATH/cobol2rust.py]\n\
         \x20      [--python PATH] [--rustc PATH] [--ferrobol PATH] [--ourobol DIR] [--cc PATH] [--work DIR] [--no-minimize] [--min-budget N] [--known-bugs]\n\
         \x20      crustsmith-diff --judge prog.cbl --compiler C [--save-sig FILE | --same-sig FILE] [tool flags]"
    );
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut nums: Vec<u64> = Vec::new();
    let mut compilers: Vec<Compiler> = Vec::new();
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let mut tools = Tools {
        cobc: env("COBC", "cobc"),
        gcobol: env("GCOBOL", "gcobol"),
        cobol2rust: std::env::var("COBOL2RUST").ok(),
        python: env("PYTHON", "python3"),
        rustc: env("RUSTC", "rustc"),
        ferrobol: env("FERROBOL", "ferrobol"),
        ourobol: std::env::var("OUROBOL").ok().map(PathBuf::from),
        cc: env("CC", "cc"),
        cobc_flags: Vec::new(),
    };
    let mut work: Option<PathBuf> = None;
    let mut do_min = true;
    let mut min_budget: i32 = 300;
    let mut known_bugs = false;
    let mut judge: Option<PathBuf> = None;
    let mut judge_compiler: Option<Compiler> = None;
    let mut save_sig: Option<PathBuf> = None;
    let mut same_sig: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let val = |i: usize| args.get(i + 1).cloned().unwrap_or_else(|| usage());
        match a {
            "--compilers" => {
                for s in val(i).split(',') {
                    match Compiler::parse(s) {
                        Some(Compiler::GnuCobol) => {
                            eprintln!("gnucobol is the reference; list the compilers to compare with it");
                            std::process::exit(2);
                        }
                        Some(c) => compilers.push(c),
                        None => {
                            eprintln!("unknown compiler {:?} (gcobol, cobol2rust, ferrobol, ourobol)", s);
                            std::process::exit(2);
                        }
                    }
                }
                i += 1;
            }
            "--cobc" => { tools.cobc = val(i); i += 1; }
            "--gcobol" => { tools.gcobol = val(i); i += 1; }
            "--cobol2rust" => { tools.cobol2rust = Some(val(i)); i += 1; }
            "--python" => { tools.python = val(i); i += 1; }
            "--rustc" => { tools.rustc = val(i); i += 1; }
            "--ferrobol" => { tools.ferrobol = val(i); i += 1; }
            "--ourobol" => { tools.ourobol = Some(PathBuf::from(val(i))); i += 1; }
            "--cc" => { tools.cc = val(i); i += 1; }
            "--work" => { work = Some(PathBuf::from(val(i))); i += 1; }
            "--judge" => { judge = Some(PathBuf::from(val(i))); i += 1; }
            "--compiler" => {
                judge_compiler = Some(Compiler::parse(&val(i)).filter(|c| *c != Compiler::GnuCobol).unwrap_or_else(|| usage()));
                i += 1;
            }
            "--save-sig" => { save_sig = Some(PathBuf::from(val(i))); i += 1; }
            "--same-sig" => { same_sig = Some(PathBuf::from(val(i))); i += 1; }
            "--no-minimize" => do_min = false,
            "--known-bugs" => known_bugs = true,
            "--min-budget" => {
                min_budget = val(i).parse().unwrap_or_else(|_| usage());
                i += 1;
            }
            "-h" | "--help" => usage(),
            other => match other.parse::<u64>() {
                Ok(v) => nums.push(v),
                Err(_) => usage(),
            },
        }
        i += 1;
    }
    if let Some(c) = judge_compiler {
        compilers.push(c);
    }
    if compilers.is_empty() {
        usage();
    }
    compilers.sort();
    compilers.dedup();
    if compilers.contains(&Compiler::Ourobol) {
        match &tools.ourobol {
            Some(d) if d.join("build").join("ouro").is_file() => {
                tools.ourobol = Some(std::fs::canonicalize(d).expect("cannot resolve --ourobol"));
            }
            _ => {
                eprintln!("ourobol needs --ourobol <checkout> (or $OUROBOL) with build/ouro built by `make`");
                std::process::exit(2);
            }
        }
    }
    if compilers.contains(&Compiler::Cobol2Rust) && tools.cobol2rust.is_none() {
        eprintln!("cobol2rust needs --cobol2rust <path to cobol2rust.py> (or $COBOL2RUST)");
        std::process::exit(2);
    }
    let n = nums.first().copied().unwrap_or(50);
    let start = nums.get(1).copied().unwrap_or(1);
    let work = work.unwrap_or_else(|| std::env::temp_dir().join(format!("crustdiff-{}", std::process::id())));
    std::fs::create_dir_all(&work).expect("cannot create work dir");
    // the compilers run inside per-program directories under it: a relative
    // --work made every path wrong there and every program a "skip"
    let work = std::fs::canonicalize(&work).expect("cannot resolve work dir");
    if let Some(file) = judge {
        // one program: print its outcome, and record or compare its signature
        let c = match (judge_compiler, compilers.as_slice()) {
            (Some(c), _) => c,
            (None, [c]) => *c,
            _ => usage(),
        };
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| {
            eprintln!("cannot read {}: {}", file.display(), e);
            std::process::exit(2);
        });
        tools.cobc_flags.push("-debug".to_string());
        let h = Harness { tools, work: work.clone(), counter: std::cell::Cell::new(0) };
        let out = h.judge(c, &text, &mut HashMap::new());
        let sig = signature(&out);
        let _ = std::fs::remove_dir_all(&work);
        println!("{} {}: {} {}", file.display(), c.name(), out.kind(), out.detail());
        if let Some(p) = save_sig {
            std::fs::write(&p, format!("{}\n", sig)).expect("cannot write --save-sig");
        }
        if let Some(p) = same_sig {
            let want = std::fs::read_to_string(&p).unwrap_or_default();
            std::process::exit(if want.trim_end() == sig { 0 } else { 1 });
        }
        std::process::exit(if out.is_bug(c) { 1 } else { 0 });
    }
    let h = Harness { tools, work: work.clone(), counter: std::cell::Cell::new(0) };

    // tally[compiler][kind] = count; reasons[compiler][first line] = count
    let mut tally: BTreeMap<Compiler, BTreeMap<&'static str, usize>> = BTreeMap::new();
    let mut reasons: BTreeMap<Compiler, BTreeMap<String, usize>> = BTreeMap::new();
    let mut kept: BTreeMap<(Compiler, &'static str), PathBuf> = BTreeMap::new();
    let mut bugs = 0usize;

    for seed in start..start + n {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed ^ 0xD1FF_5EED_0BAD_C0DE);
        let stmts = rng.random_range(20..60) as i32;
        let mut cache: HashMap<String, Result<Vec<String>, String>> = HashMap::new();
        for &c in &compilers {
            let mut prof = c.profile(known_bugs);
            prof.omit.push(Feature::ImplDefined);
            let mut g = prof.generator(seed, stmts, true);
            let tail = g.rand_tail();
            let pid = format!("COBRAND-{:08}-{}", seed, tail);
            let text = g.generate(&pid, &format!("crustsmith-diff seed={} compiler={}", seed, c.name()));
            let out = h.judge(c, &text, &mut cache);
            *tally.entry(c).or_default().entry(out.kind()).or_default() += 1;
            if matches!(out, Outcome::Reject(_)) {
                let key: String = strip_positions(out.detail()).chars().take(110).collect();
                *reasons.entry(c).or_default().entry(key).or_default() += 1;
            }
            if out != Outcome::Same && !matches!(out, Outcome::Skip(_)) && !(matches!(out, Outcome::Reject(_)) && c.is_subset()) {
                println!("seed {} {}: {} {}", seed, c.name(), out.kind(), out.detail());
            }
            if out.is_bug(c) {
                bugs += 1;
                let key = (c, out.kind());
                if !kept.contains_key(&key) {
                    let dir = work.join(format!("{}-{}-seed{}", c.name(), out.kind().to_ascii_lowercase(), seed));
                    std::fs::create_dir_all(&dir).ok();
                    std::fs::write(dir.join("prog.cbl"), &text).ok();
                    let mut small = text.clone();
                    if do_min {
                        let target = out.clone();
                        small = minimize(&text, min_budget, |cand| {
                            let mut cc = HashMap::new();
                            same_kind(&h.judge(c, cand, &mut cc), &target)
                        });
                        std::fs::write(dir.join("min.cbl"), &small).ok();
                    }
                    // record both outputs of the (smallest) reproducer
                    let mut cc = HashMap::new();
                    let fin = h.judge(c, &small, &mut cc);
                    let refout = match h.reference(&small, &mut cc) {
                        Ok(v) => v.join("\n"),
                        Err(e) => e,
                    };
                    std::fs::write(dir.join("gnucobol.out"), refout + "\n").ok();
                    if let Run::Ok(r) = h.build_and_run(c, &small) {
                        std::fs::write(dir.join(format!("{}.out", c.name())), &r.stdout).ok();
                        std::fs::write(dir.join(format!("{}.err", c.name())), &r.stderr).ok();
                    }
                    std::fs::write(dir.join("outcome.txt"), format!("{} {}\n", fin.kind(), fin.detail())).ok();
                    println!(
                        "  kept {} ({} -> {} lines)",
                        dir.display(),
                        text.lines().count(),
                        small.lines().count()
                    );
                    kept.insert(key, dir);
                }
            }
        }
    }

    println!();
    println!("{} seeds from {} (reference: GnuCOBOL)", n, start);
    for c in &compilers {
        let t = tally.get(c).cloned().unwrap_or_default();
        let parts: Vec<String> = ["same", "DIFF", "CRASH", "BROKEN", "REJECT", "skip"]
            .iter()
            .filter_map(|k| t.get(k).map(|v| format!("{} {}", v, k)))
            .collect();
        println!("  {:<10} {}", c.name(), parts.join(", "));
        if c.is_subset() {
            if let Some(r) = reasons.get(c) {
                let mut v: Vec<(&String, &usize)> = r.iter().collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                for (msg, k) in v.into_iter().take(5) {
                    println!("      {:>4} x not supported yet: {}", k, msg);
                }
            }
        }
    }
    println!("work dir: {}", work.display());
    if bugs > 0 {
        std::process::exit(1);
    }
}
