//! crustsmith CLI -- generate random, well-formed COBOL programs.
//!
//! Usage:
//!   crustsmith                            one random program on stdout
//!   crustsmith --seed 7 --statements 60 --check
//!   crustsmith --programs 100 --outdir out/

use crustsmith::{check_program, Cobsmith, Dialect, Feature, Profile, TIER2};
use std::fs;
use std::path::PathBuf;

/// Default seed: clock ^ pid, kept in the same 30-bit range as the Python
/// original's random.randrange(1 << 30).
fn random_base_seed() -> u64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    (t ^ pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)) & 0x3FFF_FFFF
}

const HELP: &str = "crustsmith: generate random, well-formed COBOL programs \
(the csmith idea, applied to COBOL).

Usage: crustsmith [OPTIONS]

Options:
      --seed <N>          base RNG seed (default: random)
      --statements <N>    approximate statement budget per program (default 40)
      --programs <N>      how many programs to emit (default 1)
      --outdir <DIR>      write programs to files in this directory
      --no-tables         do not generate tables / VARYING loops
      --no-files          do not generate file I/O / SORT statements
      --no-redefines      do not generate REDEFINES overlay groups
      --no-conditions     do not generate level-88 condition names
      --no-sort           do not generate SD records / SORT statements
      --no-binary         do not generate BINARY / COMP-5 / BINARY-LONG etc.
      --no-group-occurs   do not put OCCURS on group items
      --no-calls          do not generate CALL or a called program
      --no-class-names    do not generate SPECIAL-NAMES CLASS conditions
      --no-tier2          do not generate EVALUATE TRUE/FALSE, INSPECT
                          REPLACING, INITIALIZE, reference modification or
                          hex literals (the audit's next tier so far)
      --compat <NAME>     compatibility profile for a downstream consumer;
                          'cobol2rust' = --no-redefines --no-conditions
                          --no-sort --no-binary --no-group-occurs --no-calls
                          --no-class-names --no-tier2; 'ferrobol' =
                          ferrobol's subset
                          (see README: Target compatibility)
      --no-coverage       disable coverage-guided statement weighting
      --check             run structural validation and report it
      --prefix <PREFIX>   PROGRAM-ID prefix (default COBRAND)
      --std <DIALECT>     only emit what cobc -std=<DIALECT> accepts
                          (cobol85, cobol2002, cobol2014; default: GnuCOBOL's)
      --known-bugs        also emit valid forms that crash a known compiler
                          release (e.g. IS INITIAL on GnuCOBOL 3.1.2)
  -h, --help              print this help
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut seed: Option<u64> = None;
    let mut statements: i32 = 40;
    let mut programs: u64 = 1;
    let mut outdir: Option<PathBuf> = None;
    let mut no_tables = false;
    let mut no_files = false;
    let mut no_redefines = false;
    let mut no_conditions = false;
    let mut no_sort = false;
    let mut omit: Vec<Feature> = Vec::new();
    let mut compat: Option<String> = None;
    let mut no_coverage = false;
    let mut check = false;
    let mut prefix = "COBRAND".to_string();
    let mut std_flag: Option<String> = None;
    let mut known_bugs = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{}", HELP);
                return;
            }
            "--seed" => {
                seed = Some(args.get(i + 1).expect("--seed needs a value").parse().expect("--seed: not a number"));
                i += 1;
            }
            "--statements" => {
                statements = args.get(i + 1).expect("--statements needs a value").parse().expect("--statements: not a number");
                i += 1;
            }
            "--programs" => {
                programs = args.get(i + 1).expect("--programs needs a value").parse().expect("--programs: not a number");
                i += 1;
            }
            "--outdir" => {
                outdir = Some(PathBuf::from(args.get(i + 1).expect("--outdir needs a value")));
                i += 1;
            }
            "--no-tables" => no_tables = true,
            "--no-files" => no_files = true,
            "--no-redefines" => no_redefines = true,
            "--no-conditions" => no_conditions = true,
            "--no-sort" => no_sort = true,
            "--no-binary" => omit.push(Feature::Binary),
            "--no-group-occurs" => omit.push(Feature::GroupOccurs),
            "--no-calls" => omit.push(Feature::Calls),
            "--no-class-names" => omit.push(Feature::ClassNames),
            "--no-tier2" => omit.extend(TIER2),
            "--compat" => {
                compat = Some(args.get(i + 1).expect("--compat needs a value").clone());
                i += 1;
            }
            "--no-coverage" => no_coverage = true,
            "--check" => check = true,
            "--known-bugs" => known_bugs = true,
            "--std" => {
                std_flag = Some(args.get(i + 1).expect("--std needs a value").clone());
                i += 1;
            }
            "--prefix" => {
                prefix = args.get(i + 1).expect("--prefix needs a value").clone();
                i += 1;
            }
            other => {
                eprintln!("unknown argument: {}", other);
                eprintln!("{}", HELP);
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if let Some(c) = compat.as_deref() {
        match Profile::compat(c) {
            Some(p) => {
                no_tables |= !p.tables;
                no_files |= !p.files;
                no_redefines |= !p.redefines;
                no_conditions |= !p.conditions;
                no_sort |= !p.sort;
                omit.extend(p.omit);
            }
            None => {
                eprintln!("unknown --compat profile: {}", c);
                eprintln!("available profiles: {}", Profile::NAMES.join(", "));
                std::process::exit(2);
            }
        }
    }

    let base_seed = seed.unwrap_or_else(random_base_seed);
    let mut check_fails = 0usize;

    for idx in 0..programs {
        let s = base_seed + idx;
        let mut gen = Cobsmith::new(
            s,
            statements,
            !no_tables,
            !no_files,
            !no_redefines,
            !no_conditions,
            !no_sort,
            !no_coverage,
        )
        .with_dialect(Dialect::from_std(std_flag.as_deref()))
        .with_known_bugs(known_bugs);
        for f in &omit {
            gen = gen.without(*f);
        }
        let tail = gen.rand_tail();
        let pid = format!("{}-{:08}-{}", prefix, s, tail);
        let text = gen.generate(&pid, &format!("crustsmith seed={}", s));
        if check {
            match check_program(&text) {
                None => println!("seed {}: OK", s),
                Some(err) => {
                    println!("seed {}: FAIL: {}", s, err);
                    check_fails += 1;
                    if outdir.is_none() {
                        continue;
                    }
                }
            }
        }
        if let Some(dir) = &outdir {
            fs::create_dir_all(dir).expect("cannot create outdir");
            let path = dir.join(format!("{}.cbl", pid));
            // CRLF line endings, like the Python original on Windows
            let body = text.replace('\n', "\r\n");
            fs::write(&path, body).unwrap_or_else(|e| panic!("cannot write {}: {}", path.display(), e));
            println!("wrote {} (seed {})", path.display(), s);
        } else {
            print!("{}", text);
        }
    }

    // Non-zero exit on any structural-check failure, so CI catches regressions.
    if check && check_fails > 0 {
        eprintln!("{} structural check failure(s)", check_fails);
        std::process::exit(1);
    }
}
