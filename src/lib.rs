//! crustsmith -- a random COBOL program generator, in the spirit of csmith.
//!
//! Rust rewrite of cobsmith (Python). Every program it emits is complete,
//! syntactically valid COBOL-85; runtime pitfalls are dodged by design
//! (no division by zero, bounded loops, read-only loop counters/subscripts,
//! type-consistent MOVEs, acyclic PERFORM graph). Output is fully controlled
//! by the seed, so any failure reproduces.

pub mod exec;
pub mod reduce;

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::{HashMap, HashSet};

pub const WORDS: [&str; 30] = [
    "CUSTOMER", "ORDER", "TOTAL", "BALANCE", "INVOICE", "PARTS", "PRICE",
    "AMOUNT", "RECORD", "FIELD", "ITEM", "SUM", "COUNT", "STATUS", "FLAG",
    "NAME", "CODE", "VALUE", "RATE", "TAX", "QTY", "PAYMENT", "ACCOUNT",
    "LINE", "DETAIL", "HEADER", "TRAILER", "BATCH", "RUN", "REPORT",
];

pub const COMMENTS: [&str; 12] = [
    "sanity check", "defensive path", "edge case", "regression",
    "happy path", "tolerance", "guard clause", "boundary test",
    "smoke test", "fuzz surface", "odd corner", "known-bad input",
];

const NAME_CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";

/// Statement kinds and their base sampling weights (mirrors the Python
/// original's weighted choice lists; new kinds extend the surface).
pub const KINDS: [&str; 18] = [
    "move", "arith", "compute", "display", "if", "loop_until", "loop_varying",
    "evaluate", "inspect", "string", "perform_para", "unstring", "set_cond",
    "file_io", "sort", "group_move", "goto", "call",
];
pub const BASE_WEIGHTS: [i32; 18] = [
    18, 14, 10, 10, 12, 8, 6, 4, 3, 3, 3, 3, 3, 4, 2, 3, 2, 4,
];

/// Which COBOL standard the output has to satisfy. Mirrors cobc's `-std=`;
/// anything that is not one of the three ISO dialects is `Extended`
/// (GnuCOBOL's default, ibm, mf, ...), which also allows vendor USAGEs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Extended,
    Cobol85,
    Cobol2002,
    Cobol2014,
}

impl Dialect {
    pub fn from_std(std: Option<&str>) -> Dialect {
        match std.map(|s| s.to_ascii_lowercase()) {
            Some(ref s) if s == "cobol85" => Dialect::Cobol85,
            Some(ref s) if s == "cobol2002" => Dialect::Cobol2002,
            Some(ref s) if s == "cobol2014" => Dialect::Cobol2014,
            _ => Dialect::Extended,
        }
    }
    /// BINARY-CHAR/SHORT/LONG/DOUBLE, RECURSIVE, GOBACK: COBOL 2002 and later.
    fn has_2002(self) -> bool {
        self != Dialect::Cobol85
    }
    /// COMP-5 is an IBM/MF extension that the ISO dialects reject.
    fn has_comp5(self) -> bool {
        self == Dialect::Extended
    }
}

/// How the program text is cased (S15: real sources are not all upper case).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Case {
    Upper,
    Lower,
    Mixed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Num,
    Alpha,
    Grp,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub kind: Kind,
    pub pic: String,
    pub int_digits: i32,
    pub frac_digits: i32,
    pub signed: bool,
    pub usage: Option<String>,
    /// loop counters must start at 0
    pub zero: bool,
    /// read-only: controlled by PERFORM/VARYING, never clobbered
    pub ro: bool,
}

#[derive(Clone, Debug)]
pub struct Arr {
    pub group: Var,
    pub item: Var,
    pub sub: Var,
    pub count: i32,
    /// OCCURS on a group (D10): (row name, FILLER width). The item is then
    /// a level-10 field inside a level-05 `row OCCURS n TIMES`.
    pub row: Option<(String, i32)>,
}

/// A called subprogram (I01/I03/P07): its PROGRAM-ID, the caller-side
/// arguments (matching the callee's LINKAGE items one for one) and its text.
#[derive(Clone, Debug)]
struct SubProg {
    pid: String,
    args: Vec<String>,
    text: String,
}

pub struct Cobsmith {
    pub rng: StdRng,
    budget: i32,
    lines: Vec<String>,
    depth: usize,
    num: Vec<Var>,
    alpha: Vec<Var>,
    arrays: Vec<Arr>,
    /// stack of scopes: (subscript variable name, array index)
    scopes: Vec<Vec<(String, usize)>>,
    used: HashSet<String>,
    tables: bool,
    /// file I/O + SORT enabled
    files: bool,
    /// REDEFINES overlay groups enabled
    redefines: bool,
    /// level-88 condition names enabled
    conditions: bool,
    /// SD records / SORT ... USING/GIVING enabled
    sort: bool,
    /// coverage-guided statement mix (bias toward rarely generated kinds)
    coverage: bool,
    kind_counts: Vec<i32>,
    /// level-88 condition names: (cond name, value spec)
    conds: Vec<(String, String)>,
    /// numeric var name -> condition name + spec (emitted right after the 01)
    cond_of: HashMap<String, (String, String)>,
    /// vars whose declarations are emitted via extra_decls instead of flat
    suppress_flat: HashSet<String>,
    extra_decls: Vec<String>,
    pid: String,
    // file I/O names
    file_id: String,
    file_rec: String,
    file_eof: String,
    // sort names
    s_file: String,
    s_rec: String,
    s_in: String,
    s_in_rec: String,
    s_out: String,
    s_out_rec: String,
    paras: Vec<String>,
    current_para: Option<String>,
    /// array index -> the paragraph whose PERFORM VARYING loops walk it ("" is
    /// the main line). One owner per table: a paragraph PERFORMed from inside
    /// a loop must not run its own loop on the same subscript, or the caller's
    /// loop reads one past the end of the table.
    arr_owner: HashMap<usize, String>,
    dialect: Dialect,
    /// record pairs with identical layout, so `MOVE a TO b` is a safe group move
    records: Vec<(String, String)>,
    /// SPECIAL-NAMES class name (P03), usable as `IF x IS <class>`
    class_name: Option<String>,
    /// paragraph -> its EXIT paragraph (C14 GO TO target, C07 PERFORM THRU)
    para_exit: HashMap<String, String>,
    /// SECTION headers in the procedure division (P05): (name, first paragraph index)
    sections: Vec<(String, usize)>,
    /// LINKAGE SECTION items when this generator writes a called subprogram
    linkage: Vec<Var>,
    sub: Option<SubProg>,
    /// whether a nested generator may add a subprogram of its own
    allow_sub: bool,
    /// also emit forms that crash a known compiler release (see KNOWN_BUGS)
    known_bugs: bool,
    /// forms a downstream tool has not implemented yet (see `without`)
    omit: HashSet<Feature>,
}

/// Generated forms that can be switched off for a downstream tool that
/// accepts a subset of COBOL (`--compat`, `--no-<feature>`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Feature {
    /// BINARY, COMP-5, BINARY-CHAR/SHORT/LONG/DOUBLE
    Binary,
    /// OCCURS on a group item
    GroupOccurs,
    /// CALL and the called program
    Calls,
    /// SPECIAL-NAMES CLASS names and class conditions
    ClassNames,
    /// Forms whose output the standard leaves to the implementation, so two
    /// correct compilers may print different things: writing text into an
    /// alphanumeric view of numeric storage (invalid numeric data), LOW- and
    /// HIGH-VALUES (raw bytes on DISPLAY), binary items (digit count, and
    /// whether the PICTURE or the storage bounds a size error), INSPECT tallying into an item
    /// with decimals, arithmetic results too big for their receiver
    /// (arithmetic gets ON SIZE ERROR), STRING / UNSTRING into their own
    /// source, and table items that were never given a value (they are
    /// zeroed first). Differential fuzzing turns these off.
    ImplDefined,
    /// ON SIZE ERROR phrases (written only when ImplDefined is off)
    SizeError,
    /// Running a COMPUTE ... ON SIZE ERROR before the first one in the source
    /// has run (gcobol 15.2 dies with SIGSEGV). Without it, a program that has
    /// one begins with a COMPUTE ... ON SIZE ERROR that runs first.
    SizeErrorOrder,
    /// A subtraction whose operand is a product with a compound factor
    /// (`B - X * Y * Z`, `(A + B) * C - D`): gcobol 15.2 gets it wrong and
    /// misses the size error. Without it, a COMPUTE expression with a binary
    /// minus, a multiplication and three operators is drawn again.
    ProductSubtraction,
    /// DIVIDE ... GIVING ... REMAINDER. gcobol 15.2 takes a size error and
    /// stores remainder 0 when the dividend is negative.
    Remainder,
    /// PROCEDURE DIVISION SECTIONs
    Sections,
    /// ALL "literal" (VALUE ALL, MOVE ALL, UNSTRING DELIMITED BY ALL) and
    /// QUOTE / QUOTES
    RareFiguratives,
    /// Shorthand pictures and usages: `S999V99` (without it `S9(3)V99`) and
    /// a bare `PACKED-DECIMAL` (without it `USAGE PACKED-DECIMAL`)
    PicShorthand,
    /// EXIT paragraphs: PERFORM ... THRU and GO TO
    PerformThru,
    /// END-STRING and END-UNSTRING (the statements are still written)
    StringTerminators,
    /// Negative numeric literals (`MOVE -5 TO X`, `VALUE -5`)
    NegativeLiterals,
    /// SET condition-name TO TRUE
    SetToTrue,
    /// EVALUATE TRUE / EVALUATE FALSE with conditions in the WHENs (C04)
    EvaluateTrue,
    /// INSPECT ... REPLACING (T08)
    InspectReplacing,
    /// Reference modification `X(off:len)` on a MOVE's source or target,
    /// sometimes with arithmetic in the offset (M07, M08, M09)
    RefMod,
    /// A MOVE source reference-modified with no length (`A(off:)`). gcobol
    /// 15.2 and 16 move LENGTH OF A characters from the offset when the target is
    /// as long as A, so the target gets bytes from past the end of A.
    /// Without it, a source's reference modification always has a length.
    RefModTail,
    /// INITIALIZE, with or without REPLACING ... DATA BY (M12)
    Initialize,
    /// Hexadecimal literals `X"41"` (M18; COBOL 2002 and later)
    HexLiterals,
    /// Numeric items with decimal places (`9(5)V99`)
    Decimals,
    /// USAGE PACKED-DECIMAL
    PackedDecimal,
    /// Level-88 value ranges (`VALUE 1 THRU 5`); without them a condition
    /// name gets a single value
    ConditionRanges,
    /// STRING, UNSTRING and INSPECT statements
    StringOps,
    /// Division inside a COMPUTE expression; without it `/` becomes `*`
    /// (the DIVIDE statement is still written)
    Quotients,
}

/// The next-tier audit forms crustsmith writes so far (issue #1, action 2).
/// `--no-tier2` (and both compat profiles) leave all of them out.
pub const TIER2: [Feature; 5] = [
    Feature::EvaluateTrue,
    Feature::InspectReplacing,
    Feature::RefMod,
    Feature::Initialize,
    Feature::HexLiterals,
];

/// Valid COBOL that a released compiler gets wrong. Off by default so a fuzz
/// run stays green on stock toolchains; `--known-bugs` turns them back on.
///
/// - GnuCOBOL 3.1.2: after a CALL to an `IS INITIAL` program compiled in the
///   same source file, the caller's next COMPUTE dies with SIGSEGV. Splitting
///   the programs into two files works. Reproducer: tools/repro/initial-compute.cbl.
pub const KNOWN_BUGS: &[&str] = &["gnucobol-3.1.2-initial-compute"];

/// What a downstream compiler accepts: the generator switches it needs.
/// `--compat <name>` on the CLI and `crustsmith-diff` both use these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub tables: bool,
    pub files: bool,
    pub redefines: bool,
    pub conditions: bool,
    pub sort: bool,
    pub omit: Vec<Feature>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { tables: true, files: true, redefines: true, conditions: true, sort: true, omit: Vec::new() }
    }
}

impl Profile {
    /// The named compat profile, or None if there is no such profile.
    pub fn compat(name: &str) -> Option<Profile> {
        match name {
            "cobol2rust" => Some(Profile {
                redefines: false,
                conditions: false,
                sort: false,
                omit: vec![
                    Feature::Binary,
                    Feature::GroupOccurs,
                    Feature::Calls,
                    Feature::ClassNames,
                    Feature::SizeError,
                    // cobol2rust v0.3.0 rejects reference modification; the
                    // other next-tier forms are not checked against it yet
                    Feature::EvaluateTrue,
                    Feature::InspectReplacing,
                    Feature::RefMod,
                    Feature::Initialize,
                    Feature::HexLiterals,
                ],
                ..Profile::default()
            }),
            "ferrobol" => Some(Profile {
                tables: false,
                files: false,
                sort: false,
                omit: vec![
                    Feature::Binary,
                    Feature::ClassNames,
                    Feature::Sections,
                    Feature::RareFiguratives,
                    Feature::PicShorthand,
                    Feature::PerformThru,
                    Feature::StringTerminators,
                    Feature::SizeError,
                    Feature::Remainder,
                    Feature::Calls,
                    Feature::NegativeLiterals,
                    Feature::SetToTrue,
                    // the audit's next tier (issue #1, action 2), not yet
                    // checked against ferrobol
                    Feature::EvaluateTrue,
                    Feature::InspectReplacing,
                    Feature::RefMod,
                    Feature::Initialize,
                    Feature::HexLiterals,
                ],
                ..Profile::default()
            }),
            "ourobol" => Some(Profile {
                files: false,
                sort: false,
                omit: vec![
                    Feature::Binary,
                    Feature::Calls,
                    Feature::ClassNames,
                    Feature::Decimals,
                    Feature::PackedDecimal,
                    Feature::ConditionRanges,
                    Feature::SizeError,
                    Feature::StringOps,
                    Feature::Quotients,
                    // the audit's next tier (issue #1, action 2), not yet
                    // checked against ourobol
                    Feature::EvaluateTrue,
                    Feature::InspectReplacing,
                    Feature::RefMod,
                    Feature::Initialize,
                    Feature::HexLiterals,
                ],
                ..Profile::default()
            }),
            _ => None,
        }
    }

    pub const NAMES: &'static [&'static str] = &["cobol2rust", "ferrobol", "ourobol"];

    /// A generator for `seed` restricted to this profile.
    pub fn generator(&self, seed: u64, statements: i32, coverage: bool) -> Cobsmith {
        let mut g = Cobsmith::new(
            seed,
            statements,
            self.tables,
            self.files,
            self.redefines,
            self.conditions,
            self.sort,
            coverage,
        );
        for f in &self.omit {
            g = g.without(*f);
        }
        g
    }
}

impl Cobsmith {
    pub fn new(
        seed: u64,
        statements: i32,
        tables: bool,
        files: bool,
        redefines: bool,
        conditions: bool,
        sort: bool,
        coverage: bool,
    ) -> Self {
        Cobsmith {
            rng: StdRng::seed_from_u64(seed),
            budget: statements,
            lines: Vec::new(),
            depth: 0,
            num: Vec::new(),
            alpha: Vec::new(),
            arrays: Vec::new(),
            scopes: Vec::new(),
            used: HashSet::new(),
            tables,
            files,
            redefines,
            conditions,
            sort,
            coverage,
            kind_counts: vec![0; KINDS.len()],
            conds: Vec::new(),
            cond_of: HashMap::new(),
            suppress_flat: HashSet::new(),
            extra_decls: Vec::new(),
            pid: String::new(),
            file_id: String::new(),
            file_rec: String::new(),
            file_eof: String::new(),
            s_file: String::new(),
            s_rec: String::new(),
            s_in: String::new(),
            s_in_rec: String::new(),
            s_out: String::new(),
            s_out_rec: String::new(),
            paras: Vec::new(),
            current_para: None,
            arr_owner: HashMap::new(),
            dialect: Dialect::Extended,
            records: Vec::new(),
            class_name: None,
            para_exit: HashMap::new(),
            sections: Vec::new(),
            linkage: Vec::new(),
            sub: None,
            allow_sub: true,
            known_bugs: false,
            omit: HashSet::new(),
        }
    }

    /// Also emit valid forms that crash a known compiler release (KNOWN_BUGS).
    /// Never generate `feature`.
    pub fn without(mut self, feature: Feature) -> Self {
        self.omit.insert(feature);
        self
    }

    fn allows(&self, feature: Feature) -> bool {
        !self.omit.contains(&feature)
    }

    pub fn with_known_bugs(mut self, on: bool) -> Self {
        self.known_bugs = on;
        self
    }

    /// Restrict the output to what `cobc -std=<dialect>` accepts.
    pub fn with_dialect(mut self, dialect: Dialect) -> Self {
        self.dialect = dialect;
        self
    }

    /// PROGRAM-ID tail drawn from the same stream as the program itself.
    pub fn rand_tail(&mut self) -> u32 {
        self.rng.random_range(10..100)
    }

    // ------------------------------------------------------------------ names

    fn new_name(&mut self, prefix: &str) -> String {
        loop {
            let mut tail = String::new();
            for _ in 0..3 {
                let i = self.rng.random_range(0..NAME_CHARS.len());
                tail.push(NAME_CHARS[i] as char);
            }
            let name = format!("{}-{}{}", prefix, tail, self.rng.random_range(1..100));
            if !self.used.contains(&name) && name.len() <= 24 {
                self.used.insert(name.clone());
                return name;
            }
        }
    }

    // ------------------------------------------------------------ output io

    /// Fixed-format COBOL: keep lines <= `limit` columns by wrapping at
    /// whitespace outside string literals. A continuation line may start
    /// anywhere in area B (col >= 12), so ind+8 is legal.
    ///
    /// A continuation line never starts with `*`: ferrobol (and some other
    /// tools) read a line whose first non-blank character is `*` as a
    /// comment, which silently drops the rest of an expression. When the
    /// break would land just before a `*` operator, the operand in front of
    /// it moves down too (`A + 1` / `* A` becomes `A +` / `1 * A`).
    pub fn fit(line: &str, limit: usize) -> Vec<String> {
        if line.len() <= limit {
            return vec![line.to_string()];
        }
        let stripped = line.trim_start_matches(' ');
        let ind = line.len() - stripped.len();
        let words = tokenize(stripped, false);
        let maxw = words.iter().map(|w| w.len()).max().unwrap_or(0);
        // continuation lines just need to start in area B (col >= 12);
        // cap the indent so even the longest word fits within the limit
        let cap = if limit > maxw { limit - maxw } else { 0 };
        let cont_len = (ind + 8).min(cap.max(12));
        let cont = " ".repeat(cont_len);
        let parts = tokenize(stripped, true);
        let mut out: Vec<String> = Vec::new();
        let mut cur = " ".repeat(ind);
        // where the last word on `cur` starts (a string literal is one word)
        let mut last_word: Option<usize> = None;
        for p in parts {
            if cur.len() + p.len() > limit && !cur.trim().is_empty() && !p.trim().is_empty() {
                let keep = last_word.filter(|&i| p.starts_with('*') && !cur[..i].trim().is_empty());
                match keep {
                    Some(i) => {
                        // take the last word down with the operator
                        let last = cur[i..].to_string();
                        out.push(cur[..i].trim_end().to_string());
                        cur = format!("{}{}", cont, last);
                    }
                    None => {
                        out.push(cur.trim_end().to_string());
                        cur = cont.clone();
                    }
                }
                last_word = None;
            }
            if !p.trim().is_empty() {
                last_word = Some(cur.len());
            }
            cur.push_str(&p);
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim_end().to_string());
        }
        out
    }

    fn emit(&mut self, text: &str, ind: Option<usize>) {
        let ind = ind.unwrap_or(12 + 4 * self.depth);
        let line = format!("{}{}", " ".repeat(ind), text);
        self.lines.extend(Cobsmith::fit(&line, 72));
    }

    fn comment(&mut self, text: &str) {
        self.lines.push(format!("{}*> {}", " ".repeat(8), text));
    }

    /// Terminate a trailing scope terminator with a period. A paragraph name
    /// may not directly follow an unterminated sentence, so a paragraph whose
    /// last statement is END-IF / END-PERFORM / END-EVALUATE / END-STRING
    /// needs an explicit period (GnuCOBOL requires it; valid everywhere).
    fn ensure_period(&mut self) {
        let mut i = self.lines.len();
        while i > 0 {
            i -= 1;
            if !self.lines[i].trim_start().starts_with("*>") {
                break;
            }
        }
        if i == usize::MAX || i >= self.lines.len() {
            return;
        }
        let raw = &self.lines[i];
        let trimmed = raw.trim();
        // A period is required before a paragraph name, and a scope
        // terminator (END-IF / END-PERFORM / END-EVALUATE / END-STRING /
        // END-UNSTRING / END-READ / ...) does not supply one. Terminate any
        // END- scope-terminator line so the next paragraph header parses.
        // Without StringTerminators a STRING / UNSTRING can end in its INTO
        // line, which needs the period too.
        if !trimmed.ends_with('.') {
            self.lines[i] = format!("{}.", raw.trim_end());
        }
    }

    /// Top-level simple statements end with a period.
    fn finish(&mut self, top: bool) {
        if top {
            if let Some(last) = self.lines.pop() {
                let line = format!("{}.", last);
                self.lines.extend(Cobsmith::fit(&line, 72));
            }
        }
    }

    // --------------------------------------------------------------- literals

    pub fn num_literal(&mut self, var: Option<&Var>, nonzero: bool) -> String {
        let (d, f) = match var {
            Some(v) if v.kind == Kind::Num => (v.int_digits.max(1), v.frac_digits),
            _ => (self.rng.random_range(1..5), 0),
        };
        let lo = if nonzero { 1i64 } else { 0 };
        let hi = 10i64.pow(d as u32) - 1;
        let mut s = self.rng.random_range(lo..=hi).to_string();
        if f > 0 {
            let fv = self.rng.random_range(0..10i64.pow(f as u32));
            s.push('.');
            s.push_str(&format!("{:0>width$}", fv, width = f as usize));
        }
        if let Some(v) = var {
            if v.signed && self.rng.random_bool(0.4) && self.allows(Feature::NegativeLiterals) {
                s = format!("-{}", s);
            }
        }
        s
    }

    pub fn alpha_literal(&mut self, var: Option<&Var>) -> String {
        let i = self.rng.random_range(0..WORDS.len());
        let mut w = WORDS[i].to_string();
        if let Some(v) = var {
            if v.kind == Kind::Alpha {
                w.truncate(v.int_digits.max(1) as usize);
            }
        }
        w
    }

    // ---------------------------------------------------------- data section

    fn rand_pic_num(&mut self) -> (String, i32, i32, bool, Option<String>) {
        let signed = self.rng.random_bool(0.3);
        let (pic, d) = if self.rng.random_bool(0.4) {
            let d = self.rng.random_range(2..7);
            ("9".repeat(d as usize), d)
        } else {
            let d = self.rng.random_range(2..8);
            (format!("9({})", d), d)
        };
        let mut pic = pic;
        let mut frac = 0;
        if self.rng.random_bool(0.3) && self.allows(Feature::Decimals) {
            frac = self.rng.random_range(1..4);
            pic.push('V');
            for _ in 0..frac {
                pic.push('9');
            }
        }
        let shorthand = self.allows(Feature::PicShorthand);
        let usage = if self.rng.random_bool(0.12) && self.allows(Feature::PackedDecimal) {
            // PACKED-DECIMAL is the standard USAGE; the COMP-3 abbreviation
            // is a GnuCOBOL/IBM extension that strict dialects (cobol85/2002/
            // 2014) reject as "reserved in another dialect".
            Some(if shorthand { "PACKED-DECIMAL" } else { "USAGE PACKED-DECIMAL" }.to_string())
        } else {
            None
        };
        if signed {
            if !shorthand && !pic.starts_with("9(") {
                pic = format!("9({}){}", d, &pic[d as usize..]);
            }
            pic = format!("S{}", pic);
        }
        (pic, d, frac, signed, usage)
    }

    /// Binary USAGEs (N09). BINARY with a PICTURE is COBOL-85; COMP-5 is an
    /// IBM/MF extension; BINARY-CHAR/SHORT/LONG/DOUBLE (no PICTURE) are
    /// COBOL 2002. The digit count of a PICTURE-less item is chosen so that
    /// every literal the generator writes into it is in range.
    fn rand_binary(&mut self) -> Option<(String, i32, i32, bool, Option<String>)> {
        let mut opts: Vec<&str> = vec!["BINARY"];
        let defined_only = !self.allows(Feature::ImplDefined);
        if self.dialect.has_comp5() && !defined_only {
            opts.push("COMP-5");
        }
        if self.dialect.has_2002() && !defined_only {
            opts.extend(["BINARY-CHAR", "BINARY-SHORT", "BINARY-LONG", "BINARY-DOUBLE"]);
        }
        let u = opts[self.rng.random_range(0..opts.len())];
        let d = match u {
            "BINARY-CHAR" => 2,
            "BINARY-SHORT" => 4,
            "BINARY-LONG" => 9,
            "BINARY-DOUBLE" => 18,
            _ => {
                let d = self.rng.random_range(1..10);
                let frac = if self.rng.random_bool(0.2) { self.rng.random_range(1..3) } else { 0 };
                let signed = self.rng.random_bool(0.6);
                let mut pic = format!("9({})", d);
                if frac > 0 {
                    pic.push_str(&format!("V9({})", frac));
                }
                if signed {
                    pic = format!("S{}", pic);
                }
                return Some((pic, d, frac, signed, Some(u.to_string())));
            }
        };
        Some((String::new(), d, 0, true, Some(u.to_string())))
    }

    fn add_num_var(&mut self) {
        let name = self.new_name("WS-NUM");
        // binary receivers: compilers differ on whether the PICTURE or the
        // storage bounds a size error, so they count as implementation-defined
        let binary_ok = self.allows(Feature::Binary) && self.allows(Feature::ImplDefined);
        let (pic, d, frac, signed, usage) = if self.rng.random_bool(0.25) && binary_ok {
            self.rand_binary().unwrap()
        } else {
            self.rand_pic_num()
        };
        self.num.push(Var {
            name,
            kind: Kind::Num,
            pic,
            int_digits: d,
            frac_digits: frac,
            signed,
            usage,
            zero: false,
            ro: false,
        });
    }

    fn add_alpha_var(&mut self) {
        let name = self.new_name("WS-TXT");
        let n = [5, 6, 8, 10, 12, 15, 20][self.rng.random_range(0..7)];
        self.alpha.push(Var {
            name,
            kind: Kind::Alpha,
            pic: format!("X({})", n),
            int_digits: n,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: false,
            ro: false,
        });
    }

    fn add_array(&mut self) {
        // items are numeric: they are only ever referenced from numeric
        // contexts (arithmetic operands, loop subscripts)
        let (pic, d, frac, signed, usage) = self.rand_pic_num();
        let name = self.new_name("WS-ARR");
        let group = Var {
            name: self.new_name("WS-GRP"),
            kind: Kind::Grp,
            pic: String::new(),
            int_digits: 0,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: false,
            ro: false,
        };
        let item = Var {
            name: format!("{}-ITEM", name),
            kind: Kind::Num,
            pic,
            int_digits: d,
            frac_digits: frac,
            signed,
            usage,
            zero: false,
            ro: false,
        };
        let sub = Var {
            name: self.new_name("WS-SUB"),
            kind: Kind::Num,
            pic: "9(3)".to_string(),
            int_digits: 3,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: false,
            ro: true,
        };
        let count = self.rng.random_range(3..11);
        let row = if self.rng.random_bool(0.5) && self.allows(Feature::GroupOccurs) {
            Some((self.new_name("WS-ROW"), self.rng.random_range(1..6)))
        } else {
            None
        };
        self.arrays.push(Arr { group, item, sub, count, row });
    }

    fn build_data(&mut self) {
        for _ in 0..self.rng.random_range(3..8) {
            self.add_num_var();
        }
        for _ in 0..self.rng.random_range(2..5) {
            self.add_alpha_var();
        }
        if self.tables && self.rng.random_bool(0.85) {
            for _ in 0..self.rng.random_range(1..3) {
                self.add_array();
            }
        }
        self.add_redefines_group();
        self.add_record_pair();
        self.add_condition_names();
        if !self.alpha.is_empty() && self.rng.random_bool(0.4) && self.allows(Feature::ClassNames) {
            self.class_name = Some(self.new_name("WS-CLS"));
        }
        if self.files {
            self.file_id = self.new_name("WS-FIL");
            self.file_rec = self.new_name("WS-REC");
            self.file_eof = self.new_name("WS-EOF");
            self.s_file = self.new_name("WS-SRT");
            self.s_rec = self.new_name("WS-SRCD");
            self.s_in = self.new_name("WS-SIN");
            self.s_in_rec = self.new_name("WS-SRIN");
            self.s_out = self.new_name("WS-SOU");
            self.s_out_rec = self.new_name("WS-SROUT");
        }
    }

    /// A group whose numeric field is redefined as an alphanumeric field
    /// (REDEFINES) -- both views are then usable as ordinary variables.
    fn add_redefines_group(&mut self) {
        if !self.redefines {
            return;
        }
        if !self.rng.random_bool(0.6) {
            return;
        }
        let grp = self.new_name("WS-GRP");
        let mut num = Var {
            name: self.new_name("WS-NUM"),
            kind: Kind::Num,
            pic: String::new(),
            int_digits: 3,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: false,
            ro: false,
        };
        let (pic, d, frac, signed, usage) = self.rand_pic_num();
        num.pic = pic;
        num.int_digits = d;
        num.frac_digits = frac;
        num.signed = signed;
        num.usage = usage;
        let val = self.num_literal(Some(&num), false);
        // The REDEFINES field must not be larger than the field it redefines.
        // Compute the numeric field's true storage size:
        //   DISPLAY: int_digits + frac_digits bytes (implied V, embedded sign)
        //   COMP-3 : ceil((total_digits + 1) / 2) bytes (packed, sign nibble)
        let total = num.int_digits + num.frac_digits;
        let k = if num.usage.is_some() {
            ((total + 2) / 2).max(1)
        } else {
            total.max(1)
        } as usize;
        let mut red = Var {
            name: self.new_name("WS-RED"),
            kind: Kind::Alpha,
            pic: format!("X({})", k),
            int_digits: k as i32,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: false,
            ro: false,
        };
        self.suppress_flat.insert(num.name.clone());
        self.suppress_flat.insert(red.name.clone());
        let _ = &mut red; // red only needs its name registered
        self.extra_decls.push(format!("       01 {}.", grp));
        self.extra_decls.push(format!(
            "               05 {} PIC {} VALUE {}.",
            num.name, num.pic, val
        ));
        self.extra_decls.push(format!(
            "               05 {} REDEFINES {} PIC X({}).",
            red.name, num.name, k
        ));
        // re-add without the flat 01 line: push copies for operand use
        self.num.push(num);
        if self.allows(Feature::ImplDefined) {
            self.alpha.push(red);
        }
    }

    /// Two records with the same layout (so `MOVE a TO b` is a well-defined
    /// group move, M03) plus an alphanumeric overlay of the second (a group
    /// REDEFINES, D08). Covers several FILLERs per group (D14) and VALUE on a
    /// group and with figurative constants (D19). All fields are DISPLAY, so
    /// a group VALUE of ZEROS is valid for every one of them.
    fn add_record_pair(&mut self) {
        if !self.rng.random_bool(0.6) {
            return;
        }
        // layout: Some((digits)) = numeric 9(d), None + width = X(n); FILLERs are X(k)
        enum F {
            Num(i32),
            Txt(i32),
            Filler(i32),
        }
        let mut layout: Vec<F> = Vec::new();
        for _ in 0..self.rng.random_range(2..5) {
            if self.rng.random_bool(0.35) {
                layout.push(F::Filler(self.rng.random_range(1..4)));
            }
            if self.rng.random_bool(0.5) {
                layout.push(F::Num(self.rng.random_range(2..7)));
            } else {
                layout.push(F::Txt([4, 6, 8, 10][self.rng.random_range(0..4)]));
            }
        }
        if self.rng.random_bool(0.6) {
            layout.push(F::Filler(self.rng.random_range(1..4)));
        }
        let total: i32 = layout
            .iter()
            .map(|f| match f {
                F::Num(n) | F::Txt(n) | F::Filler(n) => *n,
            })
            .sum();
        let a = self.new_name("WS-REC");
        let b = self.new_name("WS-REC");
        let zero = ["ZERO", "ZEROS", "ZEROES"][self.rng.random_range(0..3)];
        for (gi, gname) in [a.clone(), b.clone()].into_iter().enumerate() {
            if gi == 0 {
                self.extra_decls.push(format!("       01 {}.", gname));
            } else {
                self.extra_decls.push(format!("       01 {} VALUE {}.", gname, zero));
            }
            for f in &layout {
                match *f {
                    F::Num(d) => {
                        let v = Var {
                            name: self.new_name("WS-NUM"),
                            kind: Kind::Num,
                            pic: format!("9({})", d),
                            int_digits: d,
                            frac_digits: 0,
                            signed: false,
                            usage: None,
                            zero: false,
                            ro: false,
                        };
                        let val = if gi == 0 { format!(" VALUE {}", self.num_literal(Some(&v), false)) } else { String::new() };
                        self.extra_decls.push(format!("               05 {} PIC {}{}.", v.name, v.pic, val));
                        self.suppress_flat.insert(v.name.clone());
                        self.num.push(v);
                    }
                    F::Txt(n) => {
                        let v = Var {
                            name: self.new_name("WS-TXT"),
                            kind: Kind::Alpha,
                            pic: format!("X({})", n),
                            int_digits: n,
                            frac_digits: 0,
                            signed: false,
                            usage: None,
                            zero: false,
                            ro: false,
                        };
                        let val = if gi == 0 { format!(" VALUE {}", self.initial_value(&v)) } else { String::new() };
                        self.extra_decls.push(format!("               05 {} PIC {}{}.", v.name, v.pic, val));
                        self.suppress_flat.insert(v.name.clone());
                        self.alpha.push(v);
                    }
                    F::Filler(k) => {
                        let val = if gi == 0 {
                            match [" VALUE SPACES", " VALUE ALL \"-\"", " VALUE SPACE"][self.rng.random_range(0..3)] {
                                v if v.contains("ALL") && !self.allows(Feature::RareFiguratives) => " VALUE SPACES",
                                v => v,
                            }
                        } else {
                            ""
                        };
                        self.extra_decls.push(format!("               05 FILLER PIC X({}){}.", k, val));
                    }
                }
            }
        }
        // the overlay: one alphanumeric view of b, or a head and a tail.
        // It is a REDEFINES, so --no-redefines (and --compat cobol2rust) skip it.
        if !self.redefines {
            self.records.push((a, b));
            return;
        }
        let c = self.new_name("WS-OVL");
        self.extra_decls.push(format!("       01 {} REDEFINES {}.", c, b));
        let cuts: Vec<i32> = if total >= 4 && self.rng.random_bool(0.5) {
            let h = self.rng.random_range(1..total);
            vec![h, total - h]
        } else {
            vec![total]
        };
        for w in cuts {
            let v = Var {
                name: self.new_name("WS-OVX"),
                kind: Kind::Alpha,
                pic: format!("X({})", w),
                int_digits: w,
                frac_digits: 0,
                signed: false,
                usage: None,
                zero: false,
                ro: false,
            };
            self.extra_decls.push(format!("               05 {} PIC {}.", v.name, v.pic));
            self.suppress_flat.insert(v.name.clone());
            // writing text over numeric storage is invalid data
            if self.allows(Feature::ImplDefined) {
                self.alpha.push(v);
            }
        }
        self.records.push((a, b));
    }

    /// Attach 0-2 level-88 condition names to plain numeric variables.
    fn add_condition_names(&mut self) {
        if !self.conditions {
            return;
        }
        let n = self.num.len();
        if n == 0 || !self.rng.random_bool(0.7) {
            return;
        }
        let want = self.rng.random_range(1..=2).min(n);
        let mut taken = 0;
        let mut i = 0;
        while taken < want && i < n {
            let v = self.num[i].clone();
            i += 1;
            if v.ro
                || v.frac_digits > 0
                || self.cond_of.contains_key(&v.name)
                || self.suppress_flat.contains(&v.name)
            {
                continue;
            }
            let cap = 10i64.pow(v.int_digits.max(1) as u32);
            let spec = if self.rng.random_bool(0.3) || !self.allows(Feature::ConditionRanges) {
                let v0 = self.rng.random_range(0..cap.min(100));
                format!("VALUE {}", v0)
            } else {
                let lo = self.rng.random_range(0..cap.min(10));
                let hi = (lo + self.rng.random_range(1..9)).min(cap - 1);
                format!("VALUE {} THRU {}", lo, hi)
            };
            let cname = self.new_name("WS-CND");
            self.conds.push((cname.clone(), spec.clone()));
            self.cond_of.insert(v.name.clone(), (cname, spec));
            taken += 1;
        }
    }

    /// Initial VALUE: mostly a literal, sometimes a figurative constant or
    /// VALUE ALL (D19, M17).
    fn initial_value(&mut self, v: &Var) -> String {
        if v.zero {
            return "0".to_string();
        }
        let r = self.rng.random::<f64>();
        if v.kind == Kind::Num {
            if r < 0.1 {
                return ["ZERO", "ZEROS", "ZEROES"][self.rng.random_range(0..3)].to_string();
            }
            return self.num_literal(Some(v), false);
        }
        if r < 0.15 {
            return ["SPACE", "SPACES"][self.rng.random_range(0..2)].to_string();
        }
        if r < 0.25 {
            let ch = ["-", "*", "X", "AB"][self.rng.random_range(0..4)];
            if !self.allows(Feature::RareFiguratives) {
                return "SPACES".to_string();
            }
            return format!("ALL \"{}\"", ch);
        }
        if r < 0.3 {
            let f = ["LOW-VALUE", "LOW-VALUES", "QUOTE", "QUOTES", "ZEROS"][self.rng.random_range(0..5)];
            if (f.starts_with("LOW") && !self.allows(Feature::ImplDefined))
                || (f.starts_with("QUOTE") && !self.allows(Feature::RareFiguratives))
            {
                return "SPACES".to_string();
            }
            return f.to_string();
        }
        format!("\"{}\"", self.alpha_literal(Some(v)))
    }

    /// ` PIC <pic> [<usage>]`, or just ` <usage>` for BINARY-LONG and friends.
    fn pic_clause(v: &Var) -> String {
        let mut s = String::new();
        if !v.pic.is_empty() {
            s.push_str(&format!(" PIC {}", v.pic));
        }
        if let Some(u) = &v.usage {
            s.push_str(&format!(" {}", u));
        }
        s
    }

    fn decl_lines(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let n = self.num.len() + self.alpha.len();
        for i in 0..n {
            let v = if i < self.num.len() {
                self.num[i].clone()
            } else {
                self.alpha[i - self.num.len()].clone()
            };
            if self.suppress_flat.contains(&v.name) {
                continue;
            }
            let val = self.initial_value(&v);
            out.push(format!(
                "       01 {}{} VALUE {}.",
                v.name,
                Cobsmith::pic_clause(&v),
                val
            ));
            if let Some((cname, spec)) = self.cond_of.get(&v.name) {
                out.push(format!("               88 {} {}.", cname, spec));
            }
        }
        for a in self.arrays.clone() {
            let tail = match &a.item.usage {
                Some(u) => format!(" {}", u),
                None => String::new(),
            };
            out.push(format!("       01 {}.", a.group.name));
            if let Some((row, filler)) = &a.row {
                out.push(format!("               05 {} OCCURS {} TIMES.", row, a.count));
                out.push(format!("                  10 {} PIC {}{}.", a.item.name, a.item.pic, tail));
                out.push(format!("                  10 FILLER PIC X({}).", filler));
            } else {
                out.push(format!(
                    "               05 {} PIC {}{} OCCURS {} TIMES.",
                    a.item.name, a.item.pic, tail, a.count
                ));
            }
            out.push(format!("       01 {} PIC 9(3) VALUE 0.", a.sub.name));
        }
        out.extend(self.extra_decls.clone());
        if self.files {
            // EOF flag used by the READ ... AT END guard in file I/O statements
            out.push(format!(
                "       01 {} PIC 9 VALUE 0.",
                self.file_eof
            ));
        }
        out
    }

    // -------------------------------------------------------------- operands

    fn active_subs(&self) -> Vec<(String, usize)> {
        self.scopes.iter().flatten().cloned().collect()
    }

    fn num_operand(&mut self) -> String {
        let subs: Vec<(String, usize)> = self
            .active_subs()
            .into_iter()
            .filter(|(_, ai)| self.arrays[*ai].item.kind == Kind::Num)
            .collect();
        let r = self.rng.random::<f64>();
        if !subs.is_empty() && r < 0.3 {
            let i = self.rng.random_range(0..subs.len());
            let (sub, ai) = &subs[i];
            return format!("{}({})", self.arrays[*ai].item.name, sub);
        }
        if r < 0.65 {
            let i = self.rng.random_range(0..self.num.len());
            return self.num[i].name.clone();
        }
        self.num_literal(None, false)
    }

    /// Could the expression subtract a product with a compound factor? The
    /// generated text has at most four operands, so this is a binary minus,
    /// a multiplication, and three operators in all (a superset, on purpose).
    fn product_subtraction(e: &str) -> bool {
        let ops = [" + ", " - ", " * ", " / "].iter().map(|o| e.matches(o).count()).sum::<usize>();
        e.contains(" - ") && e.contains(" * ") && ops >= 3
    }

    fn expr(&mut self, depth: usize) -> String {
        if depth >= 2 || self.rng.random::<f64>() < 0.25 {
            return self.num_operand();
        }
        let mut op = ["+", "-", "*", "/"][self.rng.random_range(0..4)];
        if op == "/" && !self.allows(Feature::Quotients) {
            op = "*";
        }
        let a = self.expr(depth + 1);
        let mut b = self.expr(depth + 1);
        if op == "/" {
            b = self.num_literal(None, true); // never divide by zero
        }
        let mut s = format!("{} {} {}", a, op, b);
        if self.rng.random_bool(0.3) {
            s = format!("({})", s);
        }
        s
    }

    fn cond(&mut self, depth: usize) -> String {
        let mut s;
        // class condition against the SPECIAL-NAMES class: IF x IS [NOT] <class>
        if let Some(cls) = self.class_name.clone() {
            if !self.alpha.is_empty() && self.rng.random::<f64>() < 0.08 {
                let i = self.rng.random_range(0..self.alpha.len());
                let not = if self.rng.random_bool(0.3) { "NOT " } else { "" };
                return format!("{} IS {}{}", self.alpha[i].name, not, cls);
            }
        }
        // level-88 condition names: IF <COND> / IF NOT <COND>
        if !self.conds.is_empty() && self.rng.random::<f64>() < 0.15 {
            let i = self.rng.random_range(0..self.conds.len());
            let c = self.conds[i].0.clone();
            if self.rng.random_bool(0.3) {
                s = format!("NOT {}", c);
            } else {
                s = c;
            }
            return s;
        }
        if !self.alpha.is_empty() && self.rng.random::<f64>() < 0.25 {
            let i = self.rng.random_range(0..self.alpha.len());
            let v = self.alpha[i].clone();
            let op = ["=", "IS EQUAL TO", "IS NOT EQUAL TO"][self.rng.random_range(0..3)];
            let lit = self.alpha_literal(Some(&v));
            s = format!("{} {} \"{}\"", v.name, op, lit);
        } else {
            let i = self.rng.random_range(0..self.num.len());
            let v = self.num[i].clone();
            let ops = [
                ">", "<", ">=", "<=", "=",
                "IS GREATER THAN", "IS LESS THAN", "IS EQUAL TO",
            ];
            let op = ops[self.rng.random_range(0..ops.len())];
            let nsubs: Vec<(String, usize)> = self
                .active_subs()
                .into_iter()
                .filter(|(_, ai)| self.arrays[*ai].item.kind == Kind::Num)
                .collect();
            let operand;
            if !nsubs.is_empty() && self.rng.random::<f64>() < 0.2 {
                let j = self.rng.random_range(0..nsubs.len());
                let (sub, ai) = &nsubs[j];
                operand = format!("{}({})", self.arrays[*ai].item.name, sub);
            } else if self.rng.random::<f64>() < 0.6 {
                let k = self.rng.random_range(0..self.num.len());
                operand = self.num[k].name.clone();
            } else {
                operand = self.num_literal(None, false);
            }
            s = format!("{} {} {}", v.name, op, operand);
        }
        if depth < 1 && self.rng.random::<f64>() < 0.25 {
            let conj = ["AND", "OR"][self.rng.random_range(0..2)];
            let a = self.cond(depth + 1);
            let b = self.cond(depth + 1);
            s = format!("{} {} {}", a, conj, b);
        }
        s
    }

    // ------------------------------------------------------------ statements

    /// Numeric destination: never a loop counter or subscript, which are
    /// controlled by their own PERFORM/VARYING machinery and must not be
    /// clobbered by random statements (that could cause infinite loops).
    fn pick_num(&mut self) -> Var {
        let cands: Vec<usize> = (0..self.num.len()).filter(|i| !self.num[*i].ro).collect();
        if cands.is_empty() {
            let i = self.rng.random_range(0..self.num.len());
            return self.num[i].clone();
        }
        let i = cands[self.rng.random_range(0..cands.len())];
        self.num[i].clone()
    }

    fn body_stmts(&mut self, n: i32) {
        self.stmt(false); // blocks always get >= 1 stmt
        for _ in 1..n {
            if self.budget <= 0 {
                break;
            }
            self.stmt(false);
        }
    }

    fn stmt(&mut self, top: bool) {
        self.budget -= 1;
        // circuit breakers: never nest blocks absurdly deep, and never
        // recurse forever if the budget is exhausted deep inside blocks
        if self.depth >= 6 || self.budget < -200 {
            return self.s_move(top);
        }
        // available kinds with base weights
        let mut kinds: Vec<(&'static str, i32)> = Vec::new();
        let push = |k: &'static str, base: i32, avail: bool, kinds: &mut Vec<(&'static str, i32)>| {
            if avail {
                kinds.push((k, base));
            }
        };
        push("move", BASE_WEIGHTS[0], true, &mut kinds);
        push("arith", BASE_WEIGHTS[1], true, &mut kinds);
        push("compute", BASE_WEIGHTS[2], true, &mut kinds);
        push("display", BASE_WEIGHTS[3], true, &mut kinds);
        push("if", BASE_WEIGHTS[4], true, &mut kinds);
        push("loop_until", BASE_WEIGHTS[5], true, &mut kinds);
        push("loop_varying", BASE_WEIGHTS[6], self.tables, &mut kinds);
        push("evaluate", BASE_WEIGHTS[7], true, &mut kinds);
        let string_ops = self.allows(Feature::StringOps);
        push("inspect", BASE_WEIGHTS[8], string_ops && !self.alpha.is_empty(), &mut kinds);
        push("string", BASE_WEIGHTS[9], string_ops && self.alpha.len() >= 2, &mut kinds);
        push("perform_para", BASE_WEIGHTS[10], !self.paras.is_empty(), &mut kinds);
        push("unstring", BASE_WEIGHTS[11], string_ops && self.alpha.len() >= 2, &mut kinds);
        push("set_cond", BASE_WEIGHTS[12], !self.conds.is_empty(), &mut kinds);
        push("file_io", BASE_WEIGHTS[13], self.files, &mut kinds);
        push("sort", BASE_WEIGHTS[14], self.files, &mut kinds);
        push("group_move", BASE_WEIGHTS[15], !self.records.is_empty(), &mut kinds);
        let can_goto = self
            .current_para
            .as_ref()
            .map(|p| self.para_exit.contains_key(p))
            .unwrap_or(false);
        push("goto", BASE_WEIGHTS[16], can_goto, &mut kinds);
        push("call", BASE_WEIGHTS[17], self.sub.is_some(), &mut kinds);

        // coverage guidance: boost kinds that have been generated less
        // often than uniform over the available set, damp the common ones.
        let weights: Vec<f64> = if self.coverage {
            let n = kinds.len() as f64;
            let target = 1.0 / n;
            let total: i32 = kinds.iter().map(|(k, _)| self.kind_counts[KINDS.iter().position(|x| x == k).unwrap()]).sum();
            kinds.iter().map(|(k, base)| {
                let idx = KINDS.iter().position(|x| x == k).unwrap();
                let f = if total > 0 { self.kind_counts[idx] as f64 / total as f64 } else { 0.0 };
                let adj = (target / (f + 1e-9)).sqrt().clamp(0.25, 8.0);
                (*base as f64) * adj
            }).collect()
        } else {
            kinds.iter().map(|(_, b)| *b as f64).collect()
        };
        let sum: f64 = weights.iter().sum();
        let mut r = self.rng.random::<f64>() * sum;
        let mut ki = 0;
        for (i, w) in weights.iter().enumerate() {
            r -= w;
            if r <= 0.0 {
                ki = i;
                break;
            }
        }
        let kind = kinds[ki].0;
        let idx = KINDS.iter().position(|x| *x == kind).unwrap();
        self.kind_counts[idx] += 1;
        match kind {
            "move" => self.s_move(top),
            "arith" => self.s_arith(top),
            "compute" => self.s_compute(top),
            "display" => self.s_display(top),
            "if" => self.s_if(top),
            "loop_until" => self.s_loop_until(top),
            "loop_varying" => self.s_loop_varying(top),
            "evaluate" => self.s_evaluate(top),
            "inspect" => self.s_inspect(top),
            "string" => self.s_string(top),
            "perform_para" => self.s_perform_para(top),
            "unstring" => self.s_unstring(top),
            "set_cond" => self.s_set_cond(top),
            "file_io" => self.s_file_io(top),
            "sort" => self.s_sort(top),
            "group_move" => self.s_group_move(top),
            "goto" => self.s_goto(top),
            "call" => self.s_call(top),
            _ => self.s_move(top),
        }
    }

    fn s_move(&mut self, top: bool) {
        if self.allows(Feature::Initialize) && self.rng.random_bool(0.08) {
            return self.s_initialize(top);
        }
        if self.rng.random::<f64>() < 0.5 {
            let d = self.pick_num();
            let r = self.rng.random::<f64>();
            let s = if r < 0.47 {
                let i = self.rng.random_range(0..self.num.len());
                self.num[i].name.clone()
            } else if r < 0.94 {
                self.num_literal(Some(&d), false)
            } else {
                ["ZERO", "ZEROS", "ZEROES"][self.rng.random_range(0..3)].to_string()
            };
            self.emit(&format!("MOVE {} TO {}", s, d.name), None);
        } else {
            let di = self.rng.random_range(0..self.alpha.len());
            let dv = self.alpha[di].clone();
            let r = self.rng.random::<f64>();
            let s = if r < 0.1 {
                // figurative constants (M17)
                let f = [
                    "SPACE", "SPACES", "ZERO", "ZEROS", "HIGH-VALUE", "HIGH-VALUES",
                    "LOW-VALUE", "LOW-VALUES", "QUOTE", "QUOTES", "ALL \"*\"", "ALL \"AB\"",
                ];
                let pick = f[self.rng.random_range(0..f.len())];
                if ((pick.starts_with("HIGH") || pick.starts_with("LOW")) && !self.allows(Feature::ImplDefined))
                    || ((pick.starts_with("ALL") || pick.starts_with("QUOTE"))
                        && !self.allows(Feature::RareFiguratives))
                {
                    "SPACES".to_string()
                } else {
                    pick.to_string()
                }
            } else if r < 0.7 {
                let lit = self.alpha_literal(Some(&dv));
                if self.allows(Feature::HexLiterals) && self.dialect.has_2002() && self.rng.random_bool(0.15) {
                    // M18: the same text as a hexadecimal literal
                    let hex: String = lit.bytes().map(|b| format!("{:02X}", b)).collect();
                    format!("X\"{}\"", hex)
                } else {
                    format!("\"{}\"", lit)
                }
            } else {
                let i = self.rng.random_range(0..self.alpha.len());
                let sv = self.alpha[i].clone();
                // M07: a substring of the source (never of the target's own
                // storage, where the overlap would be undefined)
                if i != di && self.allows(Feature::RefMod) && self.rng.random_bool(0.3) {
                    let span = self.ref_mod(&sv, true);
                    format!("{}{}", sv.name, span)
                } else {
                    sv.name
                }
            };
            let mut dest = dv.name.clone();
            // M08: into a substring of the target
            if self.allows(Feature::RefMod) && !s.starts_with(&dest) && self.rng.random_bool(0.12) {
                let span = self.ref_mod(&dv, false);
                dest.push_str(&span);
            }
            self.emit(&format!("MOVE {} TO {}", s, dest), None);
        }
        self.finish(top);
    }

    /// `(off:len)` inside an alphanumeric item of `v.int_digits` characters,
    /// with literal bounds that always fit. The offset is sometimes written
    /// as a sum (M09: arithmetic in the span), and the length is sometimes
    /// left out (to the end of the item), on a source only while RefModTail
    /// is allowed.
    fn ref_mod(&mut self, v: &Var, source: bool) -> String {
        let n = v.int_digits.max(1);
        let off = self.rng.random_range(1..=n);
        let off_text = if off >= 2 && self.rng.random_bool(0.3) {
            let a = self.rng.random_range(1..off);
            format!("{} + {}", a, off - a)
        } else {
            off.to_string()
        };
        if self.rng.random_bool(0.2) && (!source || self.allows(Feature::RefModTail)) {
            format!("({}:)", off_text)
        } else {
            let len = self.rng.random_range(1..=n - off + 1);
            format!("({}:{})", off_text, len)
        }
    }

    /// INITIALIZE (M12): a record, a numeric item or an alphanumeric item,
    /// sometimes with REPLACING ... DATA BY a value that fits.
    fn s_initialize(&mut self, top: bool) {
        let r = self.rng.random::<f64>();
        if !self.records.is_empty() && r < 0.4 {
            let i = self.rng.random_range(0..self.records.len());
            let (a, b) = self.records[i].clone();
            let rec = if self.rng.random_bool(0.5) { a } else { b };
            let tail = match self.rng.random_range(0..4) {
                0 => format!(" REPLACING NUMERIC DATA BY {}", self.rng.random_range(0..10)),
                1 => {
                    let ch = "ABCXYZ".as_bytes()[self.rng.random_range(0..6)] as char;
                    format!(" REPLACING ALPHANUMERIC DATA BY \"{}\"", ch)
                }
                _ => String::new(),
            };
            self.emit(&format!("INITIALIZE {}{}", rec, tail), None);
        } else if r < 0.7 {
            let d = self.pick_num();
            let tail = if self.rng.random_bool(0.3) {
                format!(" REPLACING NUMERIC DATA BY {}", self.num_literal(Some(&d), false))
            } else {
                String::new()
            };
            self.emit(&format!("INITIALIZE {}{}", d.name, tail), None);
        } else {
            let i = self.rng.random_range(0..self.alpha.len());
            let v = self.alpha[i].clone();
            let tail = if self.rng.random_bool(0.3) {
                format!(" REPLACING ALPHANUMERIC DATA BY \"{}\"", self.alpha_literal(Some(&v)))
            } else {
                String::new()
            };
            self.emit(&format!("INITIALIZE {}{}", v.name, tail), None);
        }
        self.finish(top);
    }

    fn s_arith(&mut self, top: bool) {
        let op = ["add", "subtract", "multiply", "divide"][self.rng.random_range(0..4)];
        let a = self.num_operand();
        let c = self.pick_num();
        if op == "add" {
            let r = self.rng.random::<f64>();
            if r < 0.4 {
                self.emit(&format!("ADD {} TO {}", a, c.name), None);
            } else if r < 0.75 {
                let b = self.num_operand();
                self.emit(&format!("ADD {} {} TO {}", a, b, c.name), None);
            } else {
                let g = self.pick_num();
                self.emit(
                    &format!("ADD {} TO {} GIVING {}", a, g.name, c.name),
                    None,
                );
            }
        } else if op == "subtract" {
            let b = self.pick_num();
            if self.rng.random_bool(0.5) {
                self.emit(&format!("SUBTRACT {} FROM {}", a, b.name), None);
            } else {
                self.emit(
                    &format!("SUBTRACT {} FROM {} GIVING {}", a, b.name, c.name),
                    None,
                );
            }
        } else if op == "multiply" {
            if self.rng.random_bool(0.5) {
                // GIVING form: the multiplier may be a literal
                let m = self.num_operand();
                self.emit(
                    &format!("MULTIPLY {} BY {} GIVING {}", a, m, c.name),
                    None,
                );
            } else {
                // in-place form: both operands must be numeric names
                let x = self.pick_num();
                let y = self.pick_num();
                self.emit(&format!("MULTIPLY {} BY {}", x.name, y.name), None);
            }
        } else {
            let b = self.num_literal(None, true); // divisor never zero
            if self.rng.random_bool(0.7) || !self.allows(Feature::Remainder) {
                self.emit(&format!("DIVIDE {} BY {} GIVING {}", a, b, c.name), None);
            } else {
                let d = self.pick_num();
                self.emit(
                    &format!("DIVIDE {} BY {} GIVING {} REMAINDER {}", a, b, c.name, d.name),
                    None,
                );
            }
        }
        let verb = match op {
            "add" => "ADD",
            "subtract" => "SUBTRACT",
            "multiply" => "MULTIPLY",
            _ => "DIVIDE",
        };
        self.size_error_phrase(verb);
        self.finish(top);
    }

    /// Without ON SIZE ERROR, a result too big for its receiver is undefined
    /// (compilers truncate in different ways), so when implementation-defined
    /// output is off, arithmetic carries the phrase and the receiver keeps
    /// its old value instead.
    fn size_error_phrase(&mut self, verb: &str) {
        if self.allows(Feature::ImplDefined) || !self.allows(Feature::SizeError) {
            return;
        }
        self.depth += 1;
        self.emit("ON SIZE ERROR", None);
        self.depth += 1;
        self.emit("DISPLAY \"SIZE ERROR\"", None);
        self.depth -= 2;
        self.emit(&format!("END-{}", verb), None);
    }

    /// MOVE between two records of identical layout (M03 group MOVE).
    fn s_group_move(&mut self, top: bool) {
        if self.records.is_empty() {
            return self.s_move(top);
        }
        let i = self.rng.random_range(0..self.records.len());
        let (a, b) = self.records[i].clone();
        let (src, dst) = if self.rng.random_bool(0.5) { (a, b) } else { (b, a) };
        self.emit(&format!("MOVE {} TO {}", src, dst), None);
        self.finish(top);
    }

    /// Conditional GO TO the current paragraph's EXIT paragraph (C14).
    /// Forward only, and the paragraph is always PERFORMed THRU its exit,
    /// so control can never loop or leave a PERFORM range.
    fn s_goto(&mut self, top: bool) {
        let exit = match self.current_para.as_ref().and_then(|p| self.para_exit.get(p)) {
            Some(e) => e.clone(),
            None => return self.s_move(top),
        };
        let c = self.cond(0);
        self.emit(&format!("IF {}", c), None);
        self.depth += 1;
        self.emit(&format!("GO TO {}", exit), None);
        self.depth -= 1;
        self.emit("END-IF", None);
    }

    /// CALL "<literal>" USING ... (I01, I03): arguments BY REFERENCE (the
    /// default, written or implied) or BY CONTENT.
    fn s_call(&mut self, top: bool) {
        let sp = match &self.sub {
            Some(sp) => sp.clone(),
            None => return self.s_move(top),
        };
        let mut s = format!("CALL \"{}\"", sp.pid);
        if !sp.args.is_empty() {
            s.push_str(" USING");
            let r = self.rng.random::<f64>();
            if r < 0.4 {
                for a in &sp.args {
                    s.push_str(&format!(" {}", a));
                }
            } else if r < 0.7 {
                s.push_str(" BY REFERENCE");
                for a in &sp.args {
                    s.push_str(&format!(" {}", a));
                }
            } else {
                for a in &sp.args {
                    let m = if self.rng.random_bool(0.5) { "BY CONTENT" } else { "BY REFERENCE" };
                    s.push_str(&format!(" {} {}", m, a));
                }
            }
        }
        self.emit(&s, None);
        self.finish(top);
    }

    fn s_compute(&mut self, top: bool) {
        let c = self.pick_num();
        let mut e = self.expr(0);
        if !self.allows(Feature::ProductSubtraction) {
            while Cobsmith::product_subtraction(&e) {
                e = self.expr(0);
            }
        }
        self.emit(&format!("COMPUTE {} = {}", c.name, e), None);
        self.size_error_phrase("COMPUTE");
        self.finish(top);
    }

    fn s_display(&mut self, top: bool) {
        let mut parts: Vec<String> = Vec::new();
        for _ in 0..self.rng.random_range(1..3) {
            if self.rng.random::<f64>() < 0.5 {
                let all: Vec<&Var> =
                    self.num.iter().chain(self.alpha.iter()).collect();
                let i = self.rng.random_range(0..all.len());
                parts.push(all[i].name.clone());
            } else if !parts.is_empty() || self.rng.random_bool(0.5) {
                parts.push(self.num_literal(None, false));
            } else {
                let lit = self.alpha_literal(None);
                parts.push(format!("\"{}\"", lit));
            }
        }
        self.emit(&format!("DISPLAY {}", parts.join(" ")), None);
        self.finish(top);
    }

    fn s_if(&mut self, _top: bool) {
        let c = self.cond(0);
        self.emit(&format!("IF {}", c), None);
        self.depth += 1;
        let n = self.rng.random_range(1..4);
        self.body_stmts(n);
        if self.rng.random_bool(0.35) {
            self.emit("ELSE", None);
            let n = self.rng.random_range(1..3);
            self.body_stmts(n);
        }
        self.depth -= 1;
        self.emit("END-IF", None);
    }

    fn s_loop_until(&mut self, _top: bool) {
        let name = self.new_name("WS-CTR");
        self.num.push(Var {
            name: name.clone(),
            kind: Kind::Num,
            pic: "9(5)".to_string(),
            int_digits: 5,
            frac_digits: 0,
            signed: false,
            usage: None,
            zero: true,
            ro: true,
        });
        let limit = self.rng.random_range(2..13);
        self.emit(&format!("PERFORM UNTIL {} > {}", name, limit), None);
        self.depth += 1;
        let n = self.rng.random_range(1..4);
        self.body_stmts(n);
        self.emit(&format!("ADD 1 TO {}", name), None);
        self.depth -= 1;
        self.emit("END-PERFORM", None);
    }

    fn s_loop_varying(&mut self, top: bool) {
        if self.arrays.is_empty() {
            if !self.tables {
                return self.s_loop_until(top);
            }
            self.add_array();
        }
        let active: HashSet<String> = self
            .active_subs()
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        let owner = self.current_para.clone().unwrap_or_default();
        let free = |g: &Cobsmith, i: usize| {
            !active.contains(&g.arrays[i].sub.name) && g.arr_owner.get(&i).is_none_or(|o| *o == owner)
        };
        let mut cands: Vec<usize> = (0..self.arrays.len()).filter(|&i| free(self, i)).collect();
        if cands.is_empty() {
            // every table is being walked by an enclosing loop or belongs to
            // another paragraph: reusing its subscript would leave it one
            // past the end
            self.add_array();
            cands = (0..self.arrays.len()).filter(|&i| free(self, i)).collect();
            if cands.is_empty() {
                return self.s_loop_until(top);
            }
        }
        let ai = cands[self.rng.random_range(0..cands.len())];
        self.arr_owner.insert(ai, owner);
        let (count, sub_name) = (self.arrays[ai].count, self.arrays[ai].sub.name.clone());
        let step = [1, 1, 2][self.rng.random_range(0..3)];
        self.emit(
            &format!(
                "PERFORM VARYING {} FROM 1 BY {} UNTIL {} > {}",
                sub_name, step, sub_name, count
            ),
            None,
        );
        self.scopes.push(vec![(sub_name.clone(), ai)]);
        self.depth += 1;
        let n = self.rng.random_range(1..4);
        self.body_stmts(n);
        self.depth -= 1;
        self.scopes.pop();
        self.emit("END-PERFORM", None);
    }

    fn simple_stmt(&mut self, top: bool) {
        let kind = ["move", "display", "arith"][self.rng.random_range(0..3)];
        match kind {
            "move" => self.s_move(top),
            "display" => self.s_display(top),
            _ => self.s_arith(top),
        }
    }

    fn s_evaluate(&mut self, _top: bool) {
        if self.allows(Feature::EvaluateTrue) && self.rng.random_bool(0.3) {
            return self.s_evaluate_true();
        }
        let i = self.rng.random_range(0..self.num.len());
        let v = self.num[i].name.clone();
        self.emit(&format!("EVALUATE {}", v), None);
        self.depth += 1;
        for _ in 0..self.rng.random_range(2..4) {
            let lit = self.num_literal(None, false);
            self.emit(&format!("WHEN {}", lit), None);
            self.depth += 1;
            self.simple_stmt(false);
            self.depth -= 1;
        }
        self.emit("WHEN OTHER", None);
        self.depth += 1;
        self.simple_stmt(false);
        self.depth -= 1;
        self.depth -= 1;
        self.emit("END-EVALUATE", None);
    }

    /// EVALUATE TRUE (or FALSE) with a condition in each WHEN (C04). With
    /// FALSE, the first WHEN whose condition is false runs.
    fn s_evaluate_true(&mut self) {
        let subject = if self.rng.random_bool(0.25) { "FALSE" } else { "TRUE" };
        self.emit(&format!("EVALUATE {}", subject), None);
        self.depth += 1;
        for _ in 0..self.rng.random_range(1..4) {
            let c = self.cond(0);
            self.emit(&format!("WHEN {}", c), None);
            self.depth += 1;
            self.simple_stmt(false);
            self.depth -= 1;
        }
        if self.rng.random_bool(0.8) {
            self.emit("WHEN OTHER", None);
            self.depth += 1;
            self.simple_stmt(false);
            self.depth -= 1;
        }
        self.depth -= 1;
        self.emit("END-EVALUATE", None);
    }

    fn s_inspect(&mut self, top: bool) {
        let asubs: Vec<(String, usize)> = self
            .active_subs()
            .into_iter()
            .filter(|(_, ai)| self.arrays[*ai].item.kind == Kind::Alpha)
            .collect();
        let v = if !asubs.is_empty() && self.rng.random::<f64>() < 0.3 {
            let i = self.rng.random_range(0..asubs.len());
            let (sub, ai) = &asubs[i];
            format!("{}({})", self.arrays[*ai].item.name, sub)
        } else {
            let i = self.rng.random_range(0..self.alpha.len());
            self.alpha[i].name.clone()
        };
        if self.allows(Feature::InspectReplacing) && self.rng.random_bool(0.35) {
            let clause = self.replacing_clause();
            self.emit(&format!("INSPECT {} REPLACING {}", v, clause), None);
            return self.finish(top);
        }
        let mut c = self.pick_num();
        if c.frac_digits > 0 && !self.allows(Feature::ImplDefined) {
            // count into an integer item; give up on this INSPECT if none
            match self.num.iter().find(|v| !v.ro && v.frac_digits == 0).cloned() {
                Some(v) => c = v,
                None => return self.s_move(top),
            }
        }
        let ch = "ABCTUX0123456789".as_bytes()[self.rng.random_range(0..15)] as char;
        self.emit(
            &format!("INSPECT {} TALLYING {} FOR ALL \"{}\"", v, c.name, ch),
            None,
        );
        self.finish(top);
    }

    /// The REPLACING phrase of an INSPECT (T08): one-character operands, so
    /// every form is valid on any alphanumeric item.
    fn replacing_clause(&mut self) -> String {
        const CHARS: &[u8] = b"ABCTUX0123456789-*";
        let mut ch = || CHARS[self.rng.random_range(0..CHARS.len())] as char;
        let (a, b, c) = (ch(), ch(), ch());
        let mut out = match self.rng.random_range(0..4) {
            0 => format!("CHARACTERS BY \"{}\"", b),
            1 => format!("LEADING \"{}\" BY \"{}\"", a, b),
            2 => format!("FIRST \"{}\" BY \"{}\"", a, b),
            _ => format!("ALL \"{}\" BY \"{}\"", a, b),
        };
        if self.rng.random_bool(0.3) {
            let at = if self.rng.random_bool(0.5) { "AFTER" } else { "BEFORE" };
            out.push_str(&format!(" {} INITIAL \"{}\"", at, c));
        }
        out
    }

    fn s_string(&mut self, top: bool) {
        let asubs: Vec<(String, usize)> = self
            .active_subs()
            .into_iter()
            .filter(|(_, ai)| self.arrays[*ai].item.kind == Kind::Alpha)
            .collect();
        let mut src_i = None;
        let a = if !asubs.is_empty() && self.rng.random::<f64>() < 0.3 {
            let i = self.rng.random_range(0..asubs.len());
            let (sub, ai) = &asubs[i];
            format!("{}({})", self.arrays[*ai].item.name, sub)
        } else {
            let i = self.rng.random_range(0..self.alpha.len());
            src_i = Some(i);
            self.alpha[i].name.clone()
        };
        let mut ci = self.rng.random_range(0..self.alpha.len());
        if src_i == Some(ci) && !self.allows(Feature::ImplDefined) {
            // STRING into its own sending item is undefined (overlap)
            if self.alpha.len() < 2 {
                return self.s_move(top);
            }
            ci = (ci + 1) % self.alpha.len();
        }
        let lit = self.alpha_literal(None);
        self.emit(&format!("STRING {} DELIMITED BY SIZE", a), None);
        self.emit(&format!("       \"{}\" DELIMITED BY SIZE", lit), None);
        self.emit(&format!("       INTO {}", self.alpha[ci].name), None);
        if self.allows(Feature::StringTerminators) {
            self.emit("END-STRING", None);
        } else {
            self.finish(top);
        }
    }

    /// How to PERFORM paragraph `i`: through its EXIT paragraph when it has one.
    fn perform_target(&mut self, i: usize) -> String {
        let p = self.paras[i].clone();
        match self.para_exit.get(&p).cloned() {
            Some(e) => {
                let thru = if self.rng.random_bool(0.8) { "THRU" } else { "THROUGH" };
                format!("{} {} {}", p, thru, e)
            }
            None => p,
        }
    }

    fn s_perform_para(&mut self, top: bool) {
        // forward references only -> the PERFORM graph stays acyclic,
        // so paragraph recursion can never blow the runtime stack.
        // Targets are paragraphs after the current one, and SECTIONs whose
        // first paragraph is after it.
        let first = match &self.current_para {
            Some(p) => self.paras.iter().position(|x| x == p).map(|i| i + 1).unwrap_or(0),
            None => 0,
        };
        let secs: Vec<String> = self
            .sections
            .iter()
            .filter(|(_, fp)| *fp >= first)
            .map(|(n, _)| n.clone())
            .collect();
        let n_para = self.paras.len().saturating_sub(first);
        if n_para == 0 && secs.is_empty() {
            return self.s_move(top);
        }
        let k = self.rng.random_range(0..n_para + secs.len());
        let target = if k < n_para {
            self.perform_target(first + k)
        } else {
            secs[k - n_para].clone()
        };
        self.emit(&format!("PERFORM {}", target), None);
        self.finish(top);
    }

    /// UNSTRING ... DELIMITED BY SPACE|ALL "c" INTO <a1> <a2> ... END-UNSTRING
    fn s_unstring(&mut self, top: bool) {
        if self.alpha.len() < 2 {
            return self.s_move(top);
        }
        // source: any alphanumeric var
        let si = self.rng.random_range(0..self.alpha.len());
        let src = self.alpha[si].name.clone();
        // 2-4 distinct receivers
        let k = self.rng.random_range(2..=4).min(self.alpha.len());
        let mut order: Vec<usize> = (0..self.alpha.len()).collect();
        for i in (1..order.len()).rev() {
            let j = self.rng.random_range(0..=i);
            order.swap(i, j);
        }
        if !self.allows(Feature::ImplDefined) {
            // a receiver that is also the source is undefined (it is changed
            // while it is still being scanned)
            order.retain(|&i| i != si);
            if order.is_empty() {
                return self.s_move(top);
            }
        }
        let k = k.min(order.len());
        let recv: Vec<String> = order[..k].iter().map(|&i| self.alpha[i].name.clone()).collect();
        let delim = if self.rng.random_bool(0.5) {
            "SPACE".to_string()
        } else {
            let wi = self.rng.random_range(0..WORDS.len());
            let ch = WORDS[wi].chars().next().unwrap();
            if self.allows(Feature::RareFiguratives) {
                format!("ALL \"{}\"", ch)
            } else {
                format!("\"{}\"", ch)
            }
        };
        self.emit(&format!("UNSTRING {} DELIMITED BY {}", src, delim), None);
        self.emit(&format!("       INTO {}", recv.join(" ")), None);
        if self.allows(Feature::StringTerminators) {
            self.emit("END-UNSTRING", None);
        } else {
            self.finish(top);
        }
    }

    /// SET <cond-name> TO TRUE
    fn s_set_cond(&mut self, top: bool) {
        if self.conds.is_empty() || !self.allows(Feature::SetToTrue) {
            return self.s_move(top);
        }
        let i = self.rng.random_range(0..self.conds.len());
        let c = self.conds[i].0.clone();
        self.emit(&format!("SET {} TO TRUE", c), None);
        self.finish(top);
    }

    /// File I/O: write a record, read it back guarded by an EOF flag.
    /// Self-contained: the file is always created by the program itself,
    /// so OPEN INPUT can never fail at runtime.
    fn s_file_io(&mut self, top: bool) {
        if !self.files {
            return self.s_move(top);
        }
        let (fid, rec, eof) = (
            self.file_id.clone(),
            self.file_rec.clone(),
            self.file_eof.clone(),
        );
        // write phase
        self.emit(&format!("OPEN OUTPUT {}", fid), None);
        self.finish(top);
        let lit = self.alpha_literal(None);
        self.emit(&format!("MOVE \"{}\" TO {}", lit, rec), None);
        self.finish(top);
        self.emit(&format!("WRITE {}", rec), None);
        self.finish(top);
        self.emit(&format!("CLOSE {}", fid), None);
        self.finish(top);
        // read phase (single READ, EOF-guarded DISPLAY)
        self.emit(&format!("OPEN INPUT {}", fid), None);
        self.finish(top);
        self.emit(&format!("MOVE 0 TO {}", eof), None);
        self.finish(top);
        self.emit(&format!("READ {}", fid), None);
        self.depth += 1;
        self.emit(&format!("AT END MOVE 1 TO {}", eof), None);
        self.depth -= 1;
        self.emit("END-READ", None);
        self.emit(&format!("IF {} = 0", eof), None);
        self.depth += 1;
        self.emit(&format!("DISPLAY \"REC: \" {}", rec), None);
        self.finish(false);
        self.depth -= 1;
        self.emit("END-IF", None);
        self.emit(&format!("CLOSE {}", fid), None);
        self.finish(top);
    }

    /// SORT: populate an input file, then sort it into an output file.
    fn s_sort(&mut self, top: bool) {
        if !self.files || !self.sort {
            return self.s_move(top);
        }
        let (s_file, s_rec) = (self.s_file.clone(), self.s_rec.clone());
        let (s_in, s_in_rec) = (self.s_in.clone(), self.s_in_rec.clone());
        let s_out = self.s_out.clone();
        self.emit(&format!("OPEN OUTPUT {}", s_in), None);
        self.finish(top);
        let n = self.rng.random_range(2..5);
        for _ in 0..n {
            let lit = self.alpha_literal(None);
            self.emit(&format!("MOVE \"{}\" TO {}", lit, s_in_rec), None);
            self.finish(top);
            self.emit(&format!("WRITE {}", s_in_rec), None);
            self.finish(top);
        }
        self.emit(&format!("CLOSE {}", s_in), None);
        self.finish(top);
        self.emit(
            &format!("SORT {} ASCENDING KEY {} USING {} GIVING {}", s_file, s_rec, s_in, s_out),
            None,
        );
        self.finish(top);
    }

    // ---------------------------------------------------------- procedure div

    fn gen_procedure(&mut self) {
        let n_paras = self.rng.random_range(2..5) as usize;
        self.paras = (1..=n_paras).map(|i| format!("P{:02}-LOGIC", i)).collect();
        // EXIT paragraphs: the target of GO TO (C14) and of PERFORM THRU (C07)
        for p in self.paras.clone() {
            if self.rng.random_bool(0.4) && self.allows(Feature::PerformThru) {
                let e = p.replace("-LOGIC", "-EXIT");
                self.para_exit.insert(p, e);
            }
        }
        // SECTIONs (P05): once one is used, every paragraph has to be in one,
        // so the main line gets a section of its own
        let use_sections = self.rng.random_bool(0.4) && self.allows(Feature::Sections);
        if use_sections {
            let mut k = 1;
            for i in 0..n_paras {
                if i == 0 || self.rng.random_bool(0.4) {
                    self.sections.push((format!("S{:02}-SECT", k), i));
                    k += 1;
                }
            }
            self.emit("MAIN-SECT SECTION.", Some(8));
        }
        let para_share = (self.budget / 2).max(1);

        // main logic
        while self.budget > para_share {
            self.stmt(true);
            if self.rng.random_bool(0.05) {
                let i = self.rng.random_range(0..COMMENTS.len());
                self.comment(COMMENTS[i]);
            }
        }
        if !self.lines.iter().any(|l| {
            let t = l.trim_start();
            t.starts_with("PERFORM P") || t.starts_with("PERFORM S")
        }) {
            let i = self.rng.random_range(0..self.paras.len());
            let p = self.perform_target(i);
            self.emit(&format!("PERFORM {}", p), None);
            self.finish(true);
        }
        if self.sub.is_some() && !self.lines.iter().any(|l| l.trim_start().starts_with("CALL ")) {
            self.s_call(true);
        }
        self.ensure_period();

        // split the remaining budget between paragraphs
        let mut shares: Vec<i32> = Vec::new();
        let mut rem = para_share;
        for i in 0..n_paras {
            let s = if i == n_paras - 1 {
                rem
            } else {
                let hi = (rem - (n_paras as i32 - i as i32 - 1)).max(1);
                let s = self.rng.random_range(1..=hi);
                rem -= s;
                s
            };
            shares.push(s);
        }
        for (pi, (name, share)) in self.paras.clone().into_iter().zip(shares).enumerate() {
            self.current_para = Some(name.clone());
            if let Some((sec, _)) = self.sections.iter().find(|(_, fp)| *fp == pi).cloned() {
                self.emit(&format!("{} SECTION.", sec), Some(8));
            }
            // conventional paragraph header: name followed by a period
            // (required by GnuCOBOL, universally accepted elsewhere)
            self.emit(&format!("{}.", name), Some(8));
            let target = self.budget - share;
            while self.budget > target {
                self.stmt(true);
                if self.rng.random_bool(0.05) {
                    let i = self.rng.random_range(0..COMMENTS.len());
                    self.comment(COMMENTS[i]);
                }
            }
            self.ensure_period();
            if let Some(e) = self.para_exit.get(&name).cloned() {
                self.emit(&format!("{}.", e), Some(8));
                self.emit("EXIT.", None);
            }
        }
        self.current_para = None;
    }

    // ------------------------------------------------------------ subprogram

    /// Pick 1-3 caller variables to pass, and write the called program: its
    /// LINKAGE SECTION mirrors their declarations (P07, PROCEDURE DIVISION
    /// USING), and it ends in GOBACK or EXIT PROGRAM (C20).
    fn plan_subprogram(&mut self) {
        if !self.allow_sub || !self.rng.random_bool(0.5) || !self.allows(Feature::Calls) {
            return;
        }
        // never pass a loop counter or subscript: the callee writes its params
        let mut cands: Vec<Var> = self
            .num
            .iter()
            .chain(self.alpha.iter())
            .filter(|v| !v.ro)
            .cloned()
            .collect();
        if cands.is_empty() {
            return;
        }
        for i in (1..cands.len()).rev() {
            let j = self.rng.random_range(0..=i);
            cands.swap(i, j);
        }
        cands.truncate(self.rng.random_range(1..=3));
        let pid = format!("{}-SUB", self.pid);
        let seed = self.rng.random::<u64>();
        let budget = self.rng.random_range(6..16);
        let mut sub = Cobsmith::new(seed, budget, self.tables, false, self.redefines, self.conditions, self.sort, self.coverage).with_dialect(self.dialect)
            .with_known_bugs(self.known_bugs);
        sub.allow_sub = false;
        sub.omit = self.omit.clone();
        let text = sub.generate_called(&pid, &cands);
        self.sub = Some(SubProg {
            pid,
            args: cands.into_iter().map(|v| v.name).collect(),
            text,
        });
    }

    /// Generate this instance as a called program whose LINKAGE items have
    /// the same declarations as `params`.
    fn generate_called(&mut self, program_id: &str, params: &[Var]) -> String {
        self.pid = program_id.to_string();
        self.build_data();
        for p in params {
            let prefix = if p.kind == Kind::Num { "LK-NUM" } else { "LK-TXT" };
            let mut v = p.clone();
            v.name = self.new_name(prefix);
            v.zero = false;
            v.ro = false;
            self.suppress_flat.insert(v.name.clone());
            if v.kind == Kind::Num {
                self.num.push(v.clone());
            } else {
                self.alpha.push(v.clone());
            }
            self.linkage.push(v);
        }
        self.gen_procedure();
        self.render(program_id, "")
    }

    // ---------------------------------------------------------------- driver

    pub fn generate(&mut self, program_id: &str, seed_info: &str) -> String {
        self.pid = program_id.to_string();
        self.build_data();
        self.plan_subprogram();
        self.gen_procedure();
        let mut text = self.render(program_id, seed_info);
        if let Some(sp) = self.sub.take() {
            text.push_str(&sp.text);
        }
        text
    }

    fn render(&mut self, program_id: &str, seed_info: &str) -> String {
        let called = !self.linkage.is_empty() || !self.allow_sub;
        let mut out: Vec<String> = Vec::new();
        out.push("       IDENTIFICATION DIVISION.".to_string());
        // program attributes on the PROGRAM-ID line (P02); only a called
        // program gets them (INITIAL on a main program means nothing)
        let attr = if called {
            let r = self.rng.random::<f64>();
            if r < 0.3 && self.known_bugs {
                " IS INITIAL PROGRAM"
            } else if r < 0.45 && self.known_bugs {
                " INITIAL"
            } else if r < 0.6 && self.dialect.has_2002() {
                " IS RECURSIVE PROGRAM"
            } else {
                ""
            }
        } else {
            ""
        };
        out.push(format!("       PROGRAM-ID. {}{}.", program_id, attr));
        // NOTE: no AUTHOR paragraph -- it is a GnuCOBOL extension, not
        // standard COBOL, and strict -std= dialects reject it.
        if !seed_info.is_empty() {
            out.push(format!("{}*> {}", " ".repeat(6), seed_info));
        }
        // CONFIGURATION SECTION (P03 SPECIAL-NAMES, P04 OBJECT-COMPUTER)
        let mut config: Vec<String> = Vec::new();
        let computers = ["X86-64", "IBM-370", "GNU-LINUX", "ZSERIES"];
        if self.rng.random_bool(0.5) {
            let c = computers[self.rng.random_range(0..computers.len())];
            config.push(format!("       SOURCE-COMPUTER. {}.", c));
        }
        if self.rng.random_bool(0.6) {
            let c = computers[self.rng.random_range(0..computers.len())];
            config.push(format!("       OBJECT-COMPUTER. {}.", c));
        }
        if let Some(cls) = &self.class_name {
            config.push("       SPECIAL-NAMES.".to_string());
            let spec = [
                "\"A\" THRU \"Z\"",
                "\"A\" THRU \"Z\" \" \"",
                "\"0\" THRU \"9\" \"A\" THRU \"F\"",
                "\"A\" THRU \"M\" \"0\" THRU \"9\" \"-\"",
            ][self.rng.random_range(0..4)];
            config.push(format!("           CLASS {} IS {}.", cls, spec));
        }
        if !config.is_empty() || self.files {
            out.push("       ENVIRONMENT DIVISION.".to_string());
        }
        if !config.is_empty() {
            out.push("       CONFIGURATION SECTION.".to_string());
            out.extend(config);
        }
        if self.files {
            // GnuCOBOL requires a SELECT for every FD, and the ASSIGN
            // target must be a literal (SELECT f ASSIGN TO f is a
            // "redefinition" error), so the OS file name is <pid>.DAT.
            out.push("       INPUT-OUTPUT SECTION.".to_string());
            out.push("       FILE-CONTROL.".to_string());
            out.push(format!(
                "           SELECT {} ASSIGN TO \"{}.DAT\".",
                self.file_id, self.pid
            ));
            if self.sort {
                out.push(format!(
                    "           SELECT {} ASSIGN TO \"{}S.SRT\".",
                    self.s_file, self.pid
                ));
                out.push(format!(
                    "           SELECT {} ASSIGN TO \"{}IN.DAT\".",
                    self.s_in, self.pid
                ));
                out.push(format!(
                    "           SELECT {} ASSIGN TO \"{}OUT.DAT\".",
                    self.s_out, self.pid
                ));
            }
            out.push("       DATA DIVISION.".to_string());
            out.push("       FILE SECTION.".to_string());
            out.push(format!("       FD {}.", self.file_id));
            out.push(format!(
                "       01 {} PIC X({}).",
                self.file_rec,
                self.rng.random_range(10..31)
            ));
            if self.sort {
                out.push(format!("       SD {}.", self.s_file));
                out.push(format!("       01 {} PIC X({}).", self.s_rec, 20));
                out.push(format!("       FD {}.", self.s_in));
                out.push(format!("       01 {} PIC X({}).", self.s_in_rec, 20));
                out.push(format!("       FD {}.", self.s_out));
                out.push(format!("       01 {} PIC X({}).", self.s_out_rec, 20));
            }
        } else {
            out.push("       DATA DIVISION.".to_string());
        }
        out.push("       WORKING-STORAGE SECTION.".to_string());
        out.extend(self.decl_lines());
        let prime = !self.allows(Feature::SizeErrorOrder)
            && self.lines.iter().any(|l| l.trim().trim_end_matches('.') == "END-COMPUTE");
        if prime {
            out.push("       01 WS-SE-PRIME PIC 9 VALUE 0.".to_string());
        }
        if self.linkage.is_empty() {
            out.push("       PROCEDURE DIVISION.".to_string());
        } else {
            out.push("       LINKAGE SECTION.".to_string());
            for v in self.linkage.clone() {
                out.push(format!("       01 {}{}.", v.name, Cobsmith::pic_clause(&v)));
            }
            let names: Vec<String> = self.linkage.iter().map(|v| v.name.clone()).collect();
            out.push(format!("       PROCEDURE DIVISION USING {}.", names.join(" ")));
        }
        let mut body = self.lines.clone();
        let mut start: Vec<String> = Vec::new();
        if !self.allows(Feature::ImplDefined) {
            // table items have no VALUE: zero them so no program reads the
            // undefined contents (spaces in a numeric item)
            for a in &self.arrays {
                start.push(format!(
                    "            PERFORM VARYING {} FROM 1 BY 1 UNTIL {} > {}",
                    a.sub.name, a.sub.name, a.count
                ));
                start.push(format!("                MOVE ZERO TO {}({})", a.item.name, a.sub.name));
                start.push("            END-PERFORM".to_string());
            }
        }
        if prime {
            start.extend([
                "            COMPUTE WS-SE-PRIME = 0".to_string(),
                "                ON SIZE ERROR CONTINUE".to_string(),
                "            END-COMPUTE".to_string(),
            ]);
        }
        if !start.is_empty() {
            // first statement of the program, after a SECTION header if any
            let mut at = body.iter().position(|l| !l.trim_start().starts_with("*>")).unwrap_or(0);
            if body.get(at).is_some_and(|l| l.trim_end().ends_with(" SECTION.")) {
                at += 1;
            }
            let start: Vec<String> = start.iter().flat_map(|l| Cobsmith::fit(l, 72)).collect();
            body.splice(at..at, start);
        }
        out.extend(body);
        // C20: how the program ends
        let end = if called {
            if self.dialect.has_2002() && self.rng.random_bool(0.6) { "GOBACK." } else { "EXIT PROGRAM." }
        } else if self.dialect.has_2002() && self.rng.random_bool(0.3) {
            "GOBACK."
        } else {
            "STOP RUN."
        };
        // The ending gets a paragraph (or SECTION) of its own that nothing
        // PERFORMs: GOBACK inside a PERFORM range of a called program leaves
        // libcob's perform stack behind, and the next CALL crashes.
        if self.sections.is_empty() {
            out.push("        PROGRAM-DONE.".to_string());
        } else {
            out.push("        PROGRAM-DONE SECTION.".to_string());
        }
        out.push(format!("            {}", end));
        if called || self.sub.is_some() {
            out.push(format!("       END PROGRAM {}.", program_id));
        }
        let wrapped: Vec<String> = out.iter().flat_map(|l| Cobsmith::fit(l, 72)).collect();
        let cased = self.apply_case(wrapped);
        format!("{}\n", cased.join("\n"))
    }

    /// Lower- or mixed-case source (S15). String literals keep their case
    /// (they are data), and so do the PROGRAM-ID / END PROGRAM lines, so a
    /// CALL literal always names the program exactly.
    fn apply_case(&mut self, lines: Vec<String>) -> Vec<String> {
        let r = self.rng.random::<f64>();
        let mode = if r < 0.7 {
            Case::Upper
        } else if r < 0.85 {
            Case::Lower
        } else {
            Case::Mixed
        };
        if mode == Case::Upper {
            return lines;
        }
        lines
            .into_iter()
            .map(|l| {
                let t = l.trim_start();
                if t.starts_with("PROGRAM-ID.") || t.starts_with("END PROGRAM") {
                    return l;
                }
                if mode == Case::Mixed && self.rng.random_bool(0.5) {
                    return l;
                }
                let mut out = String::with_capacity(l.len());
                let mut in_q = false;
                for c in l.chars() {
                    if c == '"' {
                        in_q = !in_q;
                    }
                    out.push(if in_q { c } else { c.to_ascii_lowercase() });
                }
                out
            })
            .collect()
    }
}

/// Split into tokens: quoted strings, runs of non-whitespace, and (only when
/// `with_ws`) runs of whitespace. Mirrors Python's `re.findall(r'"[^"]*"|\S+|\s+', s)`.
fn tokenize(s: &str, with_ws: bool) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\"' {
            let mut j = i + 1;
            while j < b.len() && b[j] != b'\"' {
                j += 1;
            }
            if j < b.len() {
                out.push(s[i..=j].to_string());
                i = j + 1;
            } else {
                out.push(s[i..].to_string());
                i = b.len();
            }
        } else if b[i].is_ascii_whitespace() {
            let start = i;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if with_ws {
                out.push(s[start..i].to_string());
            }
        } else {
            let start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'\"' {
                i += 1;
            }
            out.push(s[start..i].to_string());
        }
    }
    out
}

// ------------------------------------------------------------------ checking

use cobfront::ast::{Cond, EvalObject, EvalSubject, Expr, LitKind, Operand, PerformKind, Program, Stmt};

/// Parse a program with cobfront (https://github.com/iladin/cobfront), the
/// COBOL front end shared with ferrobol and cobol2rust: GnuCOBOL's grammar,
/// with every name resolved, as cobc reads it.
pub fn parse(text: &str) -> cobfront::Parsed {
    cobfront::parse_source(
        text,
        "program.cbl",
        &mut cobfront::MemLoader::default(),
        &cobfront::Options::default(),
    )
}

/// Every program in a parsed unit, contained programs included.
pub fn programs(unit: &cobfront::ast::SourceUnit) -> Vec<&Program> {
    fn add<'a>(p: &'a Program, out: &mut Vec<&'a Program>) {
        out.push(p);
        for n in &p.nested {
            add(n, out);
        }
    }
    let mut out = vec![];
    for p in &unit.programs {
        add(p, &mut out);
    }
    out
}

/// Full structural validation:
///   1. the program parses as GnuCOBOL reads it (cobfront), every name it
///      uses declared in its own program,
///   2. every IF/EVALUATE/inline PERFORM/READ ends in its scope terminator
///      (END-IF...): the generator never relies on a period to close one,
///   3. no division by a literal zero survives.
///
/// Source may be lower or mixed case, and may hold several programs (a main
/// program and the programs it CALLs, each ended by END PROGRAM).
pub fn check_program(text: &str) -> Option<String> {
    let parsed = parse(text);
    if parsed.has_errors() {
        let d = parsed.diagnostics.iter().find(|d| d.severity == cobfront::diag::Severity::Error)?;
        return Some(format!("line {}: {}", d.pos.line, d.message.trim_start_matches("cobfront: ")));
    }
    let lines: Vec<&str> = text.lines().collect();
    for prog in programs(&parsed.unit) {
        for st in prog.statements() {
            let verb = match &st.stmt {
                Stmt::If { .. } => "IF",
                Stmt::Evaluate { .. } => "EVALUATE",
                Stmt::Perform { body: Some(_), .. } => "PERFORM",
                Stmt::Read { .. } => "READ",
                _ => "",
            };
            if !verb.is_empty() && st.end.file == 0 {
                let line = lines.get(st.end.line as usize - 1).copied().unwrap_or("");
                let tail: String = line.chars().skip(st.end.col as usize - 1).collect();
                if !tail.to_ascii_uppercase().starts_with(&format!("END-{}", verb)) {
                    return Some(format!("unclosed {} opened at line {}", verb, st.pos.line));
                }
            }
            if divides_by_zero(&st.stmt) {
                return Some(format!("line {}: division by zero literal", st.pos.line));
            }
        }
    }
    None
}

fn divides_by_zero(s: &Stmt) -> bool {
    fn zero(e: &Expr) -> bool {
        matches!(e, Expr::Operand { operand: Operand::Literal { lit } }
            if lit.kind == LitKind::Numeric && lit.value.parse::<f64>().is_ok_and(|v| v == 0.0))
    }
    fn expr(e: &Expr) -> bool {
        match e {
            Expr::Binary { op, left, right } => {
                (*op == cobfront::ast::BinOp::Div && zero(right)) || expr(left) || expr(right)
            }
            Expr::Neg { expr: x } | Expr::Plus { expr: x } => expr(x),
            Expr::Operand { .. } => false,
        }
    }
    fn cond(c: &Cond) -> bool {
        match c {
            Cond::Relation { left, right, .. } => expr(left) || expr(right),
            Cond::Class { operand, .. } | Cond::Sign { operand, .. } => expr(operand),
            Cond::Not { cond: c } => cond(c),
            Cond::And { left, right } | Cond::Or { left, right } => cond(left) || cond(right),
            _ => false,
        }
    }
    match s {
        Stmt::Compute { expr: e, .. } => expr(e),
        Stmt::If { cond: c, .. } => cond(c),
        Stmt::Perform { kind, .. } => match kind {
            PerformKind::Until { cond: c, .. } => cond(c),
            PerformKind::Varying { clauses, .. } => {
                clauses.iter().any(|v| expr(&v.from) || expr(&v.by) || cond(&v.until))
            }
            _ => false,
        },
        Stmt::Evaluate { subjects, whens, .. } => {
            subjects.iter().any(|x| match x {
                EvalSubject::Expr { expr: e } => expr(e),
                EvalSubject::Cond { cond: c } => cond(c),
                _ => false,
            }) || whens.iter().flat_map(|w| w.conditions.iter().flatten()).any(|o| match o {
                EvalObject::Cond { cond: c } => cond(c),
                EvalObject::Value { from, thru, .. } => expr(from) || thru.as_ref().is_some_and(expr),
                _ => false,
            })
        }
        Stmt::Search { whens, .. } => whens.iter().any(|w| cond(&w.cond)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen(seed: u64, stmts: i32) -> String {
        let mut g = Cobsmith::new(seed, stmts, true, true, true, true, true, true);
        let tail = g.rand_tail();
        let pid = format!("COBRAND-{:08}-{}", seed, tail);
        g.generate(&pid, &format!("test seed={}", seed))
    }

    #[test]
    fn deterministic_same_seed_same_output() {
        assert_eq!(gen(42, 40), gen(42, 40));
    }

    #[test]
    fn different_seeds_differ() {
        assert_ne!(gen(1, 40), gen(2, 40));
    }

    #[test]
    fn generated_passes_structural_check() {
        for s in 1..=150u64 {
            let text = gen(s, 50);
            assert!(
                check_program(&text).is_none(),
                "seed {} failed: {:?}",
                s,
                check_program(&text)
            );
        }
    }

    #[test]
    fn all_lines_within_72_cols() {
        for s in 1..=50u64 {
            for line in gen(s, 40).lines() {
                assert!(line.chars().count() <= 72, "long line: {}", line);
            }
        }
    }

    /// A line whose first non-blank character is `*` (other than a `*>`
    /// comment) is a comment to ferrobol, so wrapping must never make one.
    fn starts_with_star(line: &str) -> bool {
        let t = line.trim_start();
        t.starts_with('*') && !t.starts_with("*>")
    }

    #[test]
    fn fit_never_starts_a_line_with_star() {
        let line = format!("{}COMPUTE WS-RESULT-ABC12 = WS-NUM-DEF34 + WS-NUM-GHI56 * WS-NUM-JKL78", " ".repeat(12));
        let out = Cobsmith::fit(&line, 66);
        assert!(out.len() > 1, "{:?}", out);
        for l in &out {
            assert!(l.chars().count() <= 66, "long line: {}", l);
            assert!(!starts_with_star(l), "line starts with *: {:?}", out);
        }
        // the operand before the operator moved down with it
        assert!(out[1].trim_start().starts_with("WS-NUM-GHI56 * "), "{:?}", out);
        assert_eq!(out.join(" ").split_whitespace().collect::<Vec<_>>(), line.split_whitespace().collect::<Vec<_>>());
        // a string literal in front of the operator moves down whole
        let lit = format!("{}DISPLAY \"A B C D E F G H\" * X", " ".repeat(12));
        let out = Cobsmith::fit(&lit, 38);
        assert!(out.iter().all(|l| !starts_with_star(l)), "{:?}", out);
        assert!(out.iter().any(|l| l.contains("\"A B C D E F G H\"")), "{:?}", out);
    }

    #[test]
    fn no_continuation_line_starts_with_star() {
        // crustsmith issue #7: 15 of 300 ferrobol-profile programs had one
        let ferrobol = Profile::compat("ferrobol").unwrap();
        for s in 1..=300u64 {
            for (name, text) in [("default", gen(s, 40)), ("ferrobol", ferrobol.generator(s, 40, true).generate("COBRAND-X", ""))] {
                for line in text.lines() {
                    assert!(!starts_with_star(line), "{} seed {}: {:?}", name, s, line);
                }
            }
        }
    }

    #[test]
    fn no_comp3_extension_in_output() {
        // COMP-3 is rejected by strict GnuCOBOL dialects; we emit PACKED-DECIMAL.
        for s in 1..=100u64 {
            assert!(!gen(s, 40).contains("COMP-3"), "seed {} emitted COMP-3", s);
        }
    }

    #[test]
    fn no_author_paragraph() {
        // AUTHOR is a GnuCOBOL extension, not standard COBOL.
        for s in 1..=50u64 {
            assert!(!gen(s, 40).contains("AUTHOR."), "seed {} emitted AUTHOR", s);
        }
    }

    fn gen_std(seed: u64, stmts: i32, d: Dialect) -> String {
        let mut g = Cobsmith::new(seed, stmts, true, true, true, true, true, true).with_dialect(d);
        let tail = g.rand_tail();
        let pid = format!("COBRAND-{:08}-{}", seed, tail);
        g.generate(&pid, "")
    }

    #[test]
    fn audit_tier1_forms_are_generated() {
        // The 100%-share forms from the 2026-12-11 audit (issue #1, action 1)
        // must all show up somewhere in a modest batch of programs.
        let all: String = (1..=200u64).map(|s| gen(s, 50).to_uppercase()).collect();
        for (id, pat) in [
            ("C20", "GOBACK."),
            ("C20", "EXIT PROGRAM."),
            ("D08", " REDEFINES WS-REC-"),
            ("I01", "CALL \""),
            ("I03", "BY REFERENCE"),
            ("P07", "LINKAGE SECTION."),
            ("P07", "PROCEDURE DIVISION USING"),
            ("N09", " COMP-5"),
            ("N09", " BINARY-CHAR"),
            ("N09", " BINARY-SHORT"),
            ("N09", " BINARY-LONG"),
            ("N09", " BINARY-DOUBLE"),
            ("P02", " IS RECURSIVE PROGRAM."),
            ("D19", " VALUE ZEROS."),
            ("D19", " VALUE ALL \""),
            ("D19", " VALUE SPACE"),
            ("P03", "SPECIAL-NAMES."),
            ("P04", "OBJECT-COMPUTER."),
            ("P05", "S01-SECT SECTION."),
            ("C14", "GO TO P"),
            ("C07", " THRU P"),
            ("D14", "05 FILLER PIC X("),
            ("M17", "HIGH-VALUE"),
        ] {
            assert!(all.contains(pat), "{} form never generated: {}", id, pat);
        }
        // D10: OCCURS on a group, then a level-10 item under it
        assert!(all.lines().any(|l| l.contains("05 WS-ROW-") && l.contains(" OCCURS ")));
        // M03: a group MOVE between the two records of a pair
        assert!(all.lines().any(|l| {
            let t = l.trim();
            t.starts_with("MOVE WS-REC-") && t.contains(" TO WS-REC-")
        }));
        // S15: some programs are lower case
        let lower = (1..=200u64).filter(|s| gen(*s, 50).contains("procedure division")).count();
        assert!(lower > 0, "no lower-case program in 200 seeds");
    }

    #[test]
    fn omitted_features_are_never_generated() {
        for s in 1..=150u64 {
            let mut g = Cobsmith::new(s, 50, true, true, true, true, true, true)
                .without(Feature::Binary)
                .without(Feature::GroupOccurs)
                .without(Feature::Calls)
                .without(Feature::ClassNames);
            let t = g.generate("COBRAND-X", "").to_uppercase();
            for bad in ["BINARY", "COMP-5", "CALL ", "LINKAGE", "CLASS ", "WS-ROW-"] {
                assert!(!t.contains(bad), "seed {} emitted {} with it omitted", s, bad);
            }
            assert!(check_program(&t).is_none(), "seed {}", s);
        }
    }

    /// `(<n>:` or `(<n> + <n>:`: a reference modification with literal bounds
    fn has_ref_mod(t: &str) -> bool {
        t.match_indices('(').any(|(i, _)| {
            let rest = &t[i + 1..];
            let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ' ' || c == '+')).unwrap_or(rest.len());
            end > 0 && rest[..end].trim_start().starts_with(|c: char| c.is_ascii_digit()) && rest[end..].starts_with(':')
        })
    }

    #[test]
    fn audit_tier2_forms_are_generated() {
        // part of the audit's next tier (issue #1, action 2)
        let all: String = (1..=200u64).map(|s| gen(s, 50).to_uppercase()).collect();
        for (id, pat) in [
            ("C04", "EVALUATE TRUE"),
            ("C04", "EVALUATE FALSE"),
            ("T08", " REPLACING ALL \""),
            ("T08", " REPLACING LEADING \""),
            ("T08", " REPLACING FIRST \""),
            ("T08", " REPLACING CHARACTERS BY \""),
            ("T08", " INITIAL \""),
            ("M12", "INITIALIZE WS-REC-"),
            ("M12", "INITIALIZE WS-NUM-"),
            ("M12", " REPLACING NUMERIC DATA BY "),
            ("M12", " REPLACING ALPHANUMERIC DATA BY \""),
            ("M18", "MOVE X\""),
        ] {
            assert!(all.contains(pat), "{} form never generated: {}", id, pat);
        }
        // M07 (source), M08 (target), M09 (arithmetic in the offset)
        let moves: Vec<&str> = all.lines().map(str::trim).filter(|l| l.starts_with("MOVE ")).collect();
        assert!(moves.iter().any(|l| has_ref_mod(l.split(" TO ").next().unwrap())), "M07 never generated");
        assert!(moves.iter().any(|l| l.split(" TO ").nth(1).is_some_and(has_ref_mod)), "M08 never generated");
        assert!(all.contains(" + 1:") || all.contains(" + 2:") || all.contains(" + 3:"), "M09 never generated");
    }

    #[test]
    fn ref_mod_stays_inside_the_item() {
        let mut g = Cobsmith::new(7, 40, true, true, true, true, true, true);
        for n in 1..=30 {
            let v = Var {
                name: "X".to_string(),
                kind: Kind::Alpha,
                pic: format!("X({})", n),
                int_digits: n,
                frac_digits: 0,
                signed: false,
                usage: None,
                zero: false,
                ro: false,
            };
            for _ in 0..200 {
                let span = g.ref_mod(&v, true);
                let inner = &span[1..span.len() - 1];
                let (off, len) = inner.split_once(':').unwrap();
                let off: i32 = off.split('+').map(|p| p.trim().parse::<i32>().unwrap()).sum();
                assert!((1..=n).contains(&off), "{} in X({})", span, n);
                if !len.is_empty() {
                    let len: i32 = len.parse().unwrap();
                    assert!(len >= 1 && off + len - 1 <= n, "{} in X({})", span, n);
                }
            }
        }
    }

    #[test]
    fn ref_mod_target_never_overlaps_its_source() {
        for s in 1..=200u64 {
            for l in gen(s, 50).to_uppercase().lines().map(str::trim).filter(|l| l.starts_with("MOVE ")) {
                if let Some((src, dst)) = l.trim_end_matches('.').trim_start_matches("MOVE ").split_once(" TO ") {
                    if has_ref_mod(src) || has_ref_mod(dst) {
                        let base = |x: &str| x.split('(').next().unwrap().trim().to_string();
                        assert_ne!(base(src), base(dst), "seed {}: {}", s, l);
                    }
                }
            }
        }
    }

    #[test]
    fn tier2_forms_stay_out_when_omitted() {
        let tier2 = TIER2;
        for p in Profile::NAMES {
            let prof = Profile::compat(p).unwrap();
            for f in tier2 {
                assert!(prof.omit.contains(&f), "--compat {} keeps {:?}", p, f);
            }
        }
        for s in 1..=150u64 {
            let mut g = Cobsmith::new(s, 50, true, true, true, true, true, true);
            for f in tier2 {
                g = g.without(f);
            }
            let t = g.generate("COBRAND-X", "").to_uppercase();
            for bad in ["EVALUATE TRUE", "EVALUATE FALSE", " REPLACING ", "INITIALIZE", " X\""] {
                assert!(!t.contains(bad), "seed {} emitted {} with it omitted", s, bad);
            }
            assert!(!has_ref_mod(&t), "seed {} emitted a reference modification", s);
            assert!(check_program(&t).is_none(), "seed {}", s);
        }
        // hex literals are COBOL 2002: never under -std=cobol85
        for s in 1..=100u64 {
            assert!(!gen_std(s, 50, Dialect::Cobol85).to_uppercase().contains(" X\""), "seed {}", s);
        }
    }

    fn profile_text(p: &Profile, s: u64) -> String {
        let mut p = p.clone();
        p.omit.push(Feature::ImplDefined);
        p.generator(s, 50, true).generate("COBRAND-X", "").to_uppercase()
    }

    #[test]
    fn ourobol_profile_stays_in_its_subset() {
        let p = Profile::compat("ourobol").unwrap();
        for s in 1..=150u64 {
            let t = profile_text(&p, s).to_ascii_uppercase();
            for bad in [
                "PACKED-DECIMAL", "BINARY", "COMP-5", "SELECT ", " SD ", "CALL ", " CLASS ", "ON SIZE",
                "STRING ", "INSPECT ", " THRU ", " THROUGH ",
            ] {
                // PERFORM ... THRU is fine; only a level-88 VALUE range is not
                let hit = t.lines().any(|l| l.contains(bad) && !(bad.contains("THR") && l.contains("PERFORM")));
                assert!(!hit, "seed {} emitted {:?}", s, bad);
            }
            for l in t.lines() {
                if let Some(pic) = l.split(" PIC ").nth(1).and_then(|r| r.split_whitespace().next()) {
                    assert!(!pic.contains('V'), "seed {} decimal picture: {}", s, l);
                }
            }
            for l in t.lines().filter(|l| l.contains("COMPUTE") || l.trim_start().starts_with(['(', '+', '-', '*'])) {
                assert!(!l.contains(" / "), "seed {} quotient: {}", s, l);
            }
            assert!(check_program(&t).is_none(), "seed {}: {:?}", s, check_program(&t));
        }
    }

    #[test]
    fn ferrobol_profile_stays_in_its_subset() {
        let p = Profile::compat("ferrobol").unwrap();
        for s in 1..=150u64 {
            let t = profile_text(&p, s);
            for bad in [
                " SECTION.\n        P", "VARYING", "-LOGIC THRU", "-LOGIC THROUGH", "GO TO", "END-STRING", "END-UNSTRING",
                "VALUE ALL", "BY ALL", "MOVE ALL", "QUOTE", "ON SIZE", "REMAINDER", "CALL ", "TO TRUE", "MOVE -",
                "SELECT ", "COMP-5", "BINARY", " CLASS ",
            ] {
                assert!(!t.contains(bad), "seed {} emitted {:?}", s, bad);
            }
            // no shorthand signed pictures (S999V99) or bare PACKED-DECIMAL
            for w in t.split_whitespace() {
                assert!(!(w.starts_with("S9") && !w.starts_with("S9(")), "seed {} picture {}", s, w);
            }
            assert!(!t.replace("USAGE PACKED-DECIMAL", "").contains("PACKED-DECIMAL"), "seed {}", s);
            assert!(check_program(&t).is_none(), "seed {}: {:?}", s, check_program(&t));
        }
    }

    #[test]
    fn gcobol_gates_keep_programs_valid() {
        let p = Profile {
            omit: vec![Feature::SizeErrorOrder, Feature::ProductSubtraction, Feature::Remainder, Feature::RefModTail],
            ..Profile::default()
        };
        let mut primed = 0;
        let mut spans = 0;
        for s in 1..=150u64 {
            let t = profile_text(&p, s);
            assert!(!t.contains("REMAINDER"), "seed {}", s);
            for l in t.lines().map(str::trim).filter(|l| l.starts_with("MOVE ")) {
                if let Some((src, _)) = l.trim_start_matches("MOVE ").split_once(" TO ") {
                    assert!(!src.ends_with(":)"), "seed {}: {}", s, l);
                    spans += has_ref_mod(src) as usize;
                }
            }
            for l in t.lines().filter(|l| l.trim_start().starts_with("COMPUTE ")) {
                assert!(!Cobsmith::product_subtraction(l.trim()), "seed {}: {}", s, l);
            }
            if t.contains("END-COMPUTE") {
                // the priming COMPUTE is the first COMPUTE, ahead of any
                // paragraph or other statement but the table-zeroing loops
                let body = &t[t.find("PROCEDURE DIVISION").unwrap()..];
                let first = body.lines().find(|l| l.trim_start().starts_with("COMPUTE ")).unwrap();
                assert_eq!(first.trim(), "COMPUTE WS-SE-PRIME = 0", "seed {}", s);
                let before = &body[..body.find("COMPUTE WS-SE-PRIME").unwrap()];
                assert!(before.lines().skip(1).all(|l| {
                    let l = l.trim();
                    l.starts_with("*>") || l.ends_with(" SECTION.") || l.starts_with("PERFORM VARYING")
                        || l.starts_with("MOVE ZERO TO") || l == "END-PERFORM" || l.starts_with("WS-SUB-") || l.starts_with("> ") || l.chars().all(|c| c.is_ascii_digit())
                }), "seed {}: {}", s, before);
                primed += 1;
            }
            assert!(check_program(&t).is_none(), "seed {}: {:?}", s, check_program(&t));
        }
        assert!(primed > 0);
        // sources keep their (off:len) reference modifications
        assert!(spans > 0);
    }

    #[test]
    fn product_subtraction_detector() {
        assert!(Cobsmith::product_subtraction("B - 2 * C * A"));
        assert!(Cobsmith::product_subtraction("(H + Z) * D - J"));
        assert!(!Cobsmith::product_subtraction("B - C * A"));
        assert!(!Cobsmith::product_subtraction("(H + Z) * D + J"));
        assert!(!Cobsmith::product_subtraction("X * -3 + Y"));
    }

    #[test]
    fn nested_table_loops_use_different_subscripts() {
        for s in 1..=200u64 {
            let t = gen(s, 60).to_uppercase();
            let mut open: Vec<(usize, String)> = Vec::new();
            for l in t.lines() {
                let ind = l.len() - l.trim_start().len();
                let tr = l.trim();
                open.retain(|(i, _)| *i < ind || (*i == ind && !tr.starts_with("END-PERFORM")));
                if let Some(rest) = tr.strip_prefix("PERFORM VARYING ") {
                    let sub = rest.split_whitespace().next().unwrap().to_string();
                    assert!(!open.iter().any(|(_, o)| *o == sub), "seed {} reuses {}", s, sub);
                    open.push((ind, sub));
                }
            }
        }
    }

    #[test]
    fn cobol85_gets_no_2002_or_vendor_forms() {
        for s in 1..=120u64 {
            let t = gen_std(s, 50, Dialect::Cobol85).to_uppercase();
            for bad in ["BINARY-CHAR", "BINARY-SHORT", "BINARY-LONG", "BINARY-DOUBLE", "COMP-5", "RECURSIVE", "GOBACK"] {
                assert!(!t.contains(bad), "seed {} emitted {} under cobol85", s, bad);
            }
        }
    }

    #[test]
    fn iso_dialects_get_no_comp5() {
        for d in [Dialect::Cobol2002, Dialect::Cobol2014] {
            for s in 1..=80u64 {
                assert!(!gen_std(s, 50, d).to_uppercase().contains("COMP-5"), "seed {} {:?}", s, d);
            }
        }
    }

    #[test]
    fn initial_programs_only_with_known_bugs() {
        // the PROGRAM-ID line only: INITIALIZE and INSPECT ... AFTER INITIAL
        // also contain the word
        let initial = |t: &str| {
            t.to_uppercase()
                .lines()
                .any(|l| l.trim_start().starts_with("PROGRAM-ID.") && l.contains(" INITIAL"))
        };
        for s in 1..=200u64 {
            assert!(!initial(&gen(s, 50)), "seed {} emitted INITIAL", s);
        }
        let any = (1..=200u64).any(|s| {
            let mut g = Cobsmith::new(s, 50, true, true, true, true, true, true).with_known_bugs(true);
            initial(&g.generate("COBRAND-X", ""))
        });
        assert!(any, "--known-bugs never produced an INITIAL program");
    }

    #[test]
    fn dialect_from_std() {
        assert_eq!(Dialect::from_std(Some("cobol85")), Dialect::Cobol85);
        assert_eq!(Dialect::from_std(Some("COBOL2014")), Dialect::Cobol2014);
        assert_eq!(Dialect::from_std(Some("ibm")), Dialect::Extended);
        assert_eq!(Dialect::from_std(None), Dialect::Extended);
    }

    #[test]
    fn checker_handles_lower_case_and_several_programs() {
        let ok = "       identification division.\n       program-id. A.\n       data division.\n       working-storage section.\n            01 x pic 9 value 0.\n       procedure division.\n            call \"B\" using x.\n            stop run.\n       END PROGRAM A.\n       IDENTIFICATION DIVISION.\n       PROGRAM-ID. B.\n       DATA DIVISION.\n       LINKAGE SECTION.\n            01 LK PIC 9.\n       PROCEDURE DIVISION USING LK.\n            ADD 1 TO LK.\n            GOBACK.\n       END PROGRAM B.\n";
        assert_eq!(check_program(ok), None);
        // the callee cannot see the caller's x
        let bad = ok.replace("ADD 1 TO LK", "ADD 1 TO X");
        assert!(check_program(&bad).is_some());
    }

    fn wrap(body: &str) -> String {
        format!("       IDENTIFICATION DIVISION.\n       PROGRAM-ID. T.\n       DATA DIVISION.\n       WORKING-STORAGE SECTION.\n       01 X PIC 9 VALUE 1.\n       PROCEDURE DIVISION.\n{}            STOP RUN.\n", body)
    }

    #[test]
    fn checker_wants_scope_terminators() {
        // valid COBOL (the period closes the IF), but the generator never does it
        let bad = wrap("            IF X = 1\n            DISPLAY X.\n");
        assert_eq!(check_program(&bad).as_deref(), Some("unclosed IF opened at line 7"));
        let ok = wrap("            IF X = 1\n                DISPLAY X\n            END-IF\n");
        assert_eq!(check_program(&ok), None);
    }

    #[test]
    fn checker_reports_parse_errors_and_division_by_zero() {
        let bad = wrap("            MOVE TO X.\n");
        assert!(check_program(&bad).unwrap().contains("line 7"));
        let bad = wrap("            COMPUTE X = (X + 1) / 0.\n");
        assert_eq!(check_program(&bad).as_deref(), Some("line 7: division by zero literal"));
        // only a zero: dividing by 0.5 is fine
        assert_eq!(check_program(&wrap("            COMPUTE X = X / 0.5.\n")), None);
    }
}
