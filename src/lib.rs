//! crustsmith -- a random COBOL program generator, in the spirit of csmith.
//!
//! Rust rewrite of cobsmith (Python). Every program it emits is complete,
//! syntactically valid COBOL-85; runtime pitfalls are dodged by design
//! (no division by zero, bounded loops, read-only loop counters/subscripts,
//! type-consistent MOVEs, acyclic PERFORM graph). Output is fully controlled
//! by the seed, so any failure reproduces.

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
pub const KINDS: [&str; 15] = [
    "move", "arith", "compute", "display", "if", "loop_until", "loop_varying",
    "evaluate", "inspect", "string", "perform_para", "unstring", "set_cond",
    "file_io", "sort",
];
pub const BASE_WEIGHTS: [i32; 15] = [
    18, 14, 10, 10, 12, 8, 6, 4, 3, 3, 3, 3, 3, 4, 2,
];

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
}

impl Cobsmith {
    pub fn new(seed: u64, statements: i32, tables: bool, files: bool, coverage: bool) -> Self {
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
        }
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
        for p in parts {
            if cur.len() + p.len() > limit && !cur.trim().is_empty() && !p.trim().is_empty() {
                out.push(cur.trim_end().to_string());
                cur = cont.clone();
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
        if trimmed.starts_with("END-") && !trimmed.ends_with('.') {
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
            if v.signed && self.rng.random_bool(0.4) {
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
        if self.rng.random_bool(0.3) {
            frac = self.rng.random_range(1..4);
            pic.push('V');
            for _ in 0..frac {
                pic.push('9');
            }
        }
        let usage = if self.rng.random_bool(0.12) {
            // PACKED-DECIMAL is the standard USAGE; the COMP-3 abbreviation
            // is a GnuCOBOL/IBM extension that strict dialects (cobol85/2002/
            // 2014) reject as "reserved in another dialect".
            Some("PACKED-DECIMAL".to_string())
        } else {
            None
        };
        if signed {
            pic = format!("S{}", pic);
        }
        (pic, d, frac, signed, usage)
    }

    fn add_num_var(&mut self) {
        let name = self.new_name("WS-NUM");
        let (pic, d, frac, signed, usage) = self.rand_pic_num();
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
        self.arrays.push(Arr { group, item, sub, count });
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
        self.add_condition_names();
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
        self.extra_decls.push(format!("            01 {}.", grp));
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
        self.alpha.push(red);
    }

    /// Attach 0-2 level-88 condition names to plain numeric variables.
    fn add_condition_names(&mut self) {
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
            let spec = if self.rng.random_bool(0.3) {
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

    fn initial_value(&mut self, v: &Var) -> String {
        if v.zero {
            return "0".to_string();
        }
        if v.kind == Kind::Num {
            return self.num_literal(Some(v), false);
        }
        format!("\"{}\"", self.alpha_literal(Some(v)))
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
            let tail = match &v.usage {
                Some(u) => format!(" {}", u),
                None => String::new(),
            };
            let val = self.initial_value(&v);
            out.push(format!(
                "            01 {} PIC {}{} VALUE {}.",
                v.name, v.pic, tail, val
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
            out.push(format!("            01 {}.", a.group.name));
            out.push(format!(
                "               05 {} PIC {}{} OCCURS {} TIMES.",
                a.item.name, a.item.pic, tail, a.count
            ));
            out.push(format!("            01 {} PIC 9(3) VALUE 0.", a.sub.name));
        }
        out.extend(self.extra_decls.clone());
        if self.files {
            // EOF flag used by the READ ... AT END guard in file I/O statements
            out.push(format!(
                "            01 {} PIC 9 VALUE 0.",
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

    fn expr(&mut self, depth: usize) -> String {
        if depth >= 2 || self.rng.random::<f64>() < 0.25 {
            return self.num_operand();
        }
        let op = ["+", "-", "*", "/"][self.rng.random_range(0..4)];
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
        push("inspect", BASE_WEIGHTS[8], !self.alpha.is_empty(), &mut kinds);
        push("string", BASE_WEIGHTS[9], self.alpha.len() >= 2, &mut kinds);
        push("perform_para", BASE_WEIGHTS[10], !self.paras.is_empty(), &mut kinds);
        push("unstring", BASE_WEIGHTS[11], self.alpha.len() >= 2, &mut kinds);
        push("set_cond", BASE_WEIGHTS[12], !self.conds.is_empty(), &mut kinds);
        push("file_io", BASE_WEIGHTS[13], self.files, &mut kinds);
        push("sort", BASE_WEIGHTS[14], self.files, &mut kinds);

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
            _ => self.s_move(top),
        }
    }

    fn s_move(&mut self, top: bool) {
        if self.rng.random::<f64>() < 0.5 {
            let d = self.pick_num();
            let s = if self.rng.random_bool(0.5) {
                let i = self.rng.random_range(0..self.num.len());
                self.num[i].name.clone()
            } else {
                self.num_literal(Some(&d), false)
            };
            self.emit(&format!("MOVE {} TO {}", s, d.name), None);
        } else {
            let di = self.rng.random_range(0..self.alpha.len());
            let dv = self.alpha[di].clone();
            let s = if self.rng.random_bool(0.7) {
                let lit = self.alpha_literal(Some(&dv));
                format!("\"{}\"", lit)
            } else {
                let i = self.rng.random_range(0..self.alpha.len());
                self.alpha[i].name.clone()
            };
            let dest = dv.name;
            self.emit(&format!("MOVE {} TO {}", s, dest), None);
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
            if self.rng.random_bool(0.7) {
                self.emit(&format!("DIVIDE {} BY {} GIVING {}", a, b, c.name), None);
            } else {
                let d = self.pick_num();
                self.emit(
                    &format!("DIVIDE {} BY {} GIVING {} REMAINDER {}", a, b, c.name, d.name),
                    None,
                );
            }
        }
        self.finish(top);
    }

    fn s_compute(&mut self, top: bool) {
        let c = self.pick_num();
        let e = self.expr(0);
        self.emit(&format!("COMPUTE {} = {}", c.name, e), None);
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
        let mut cands: Vec<usize> = (0..self.arrays.len())
            .filter(|i| !active.contains(&self.arrays[*i].sub.name))
            .collect();
        if cands.is_empty() {
            self.add_array();
            cands = (0..self.arrays.len()).collect();
        }
        let ai = cands[self.rng.random_range(0..cands.len())];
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
        let c = self.pick_num();
        let ch = "ABCTUX0123456789".as_bytes()[self.rng.random_range(0..15)] as char;
        self.emit(
            &format!("INSPECT {} TALLYING {} FOR ALL \"{}\"", v, c.name, ch),
            None,
        );
        self.finish(top);
    }

    fn s_string(&mut self, top: bool) {
        let asubs: Vec<(String, usize)> = self
            .active_subs()
            .into_iter()
            .filter(|(_, ai)| self.arrays[*ai].item.kind == Kind::Alpha)
            .collect();
        let a = if !asubs.is_empty() && self.rng.random::<f64>() < 0.3 {
            let i = self.rng.random_range(0..asubs.len());
            let (sub, ai) = &asubs[i];
            format!("{}({})", self.arrays[*ai].item.name, sub)
        } else {
            let i = self.rng.random_range(0..self.alpha.len());
            self.alpha[i].name.clone()
        };
        let ci = self.rng.random_range(0..self.alpha.len());
        let lit = self.alpha_literal(None);
        self.emit(&format!("STRING {} DELIMITED BY SIZE", a), None);
        self.emit(&format!("       \"{}\" DELIMITED BY SIZE", lit), None);
        self.emit(&format!("       INTO {}", self.alpha[ci].name), None);
        self.emit("END-STRING", None);
        let _ = top;
    }

    fn s_perform_para(&mut self, top: bool) {
        // forward references only -> the PERFORM graph stays acyclic,
        // so paragraph recursion can never blow the runtime stack
        let idx = match &self.current_para {
            Some(p) => self.paras.iter().position(|x| x == p).unwrap_or(usize::MAX),
            None => usize::MAX,
        };
        let cands: Vec<String> = if idx == usize::MAX {
            self.paras.clone()
        } else if idx + 1 < self.paras.len() {
            self.paras[idx + 1..].to_vec()
        } else {
            Vec::new()
        };
        if cands.is_empty() {
            return self.s_move(top);
        }
        let i = self.rng.random_range(0..cands.len());
        self.emit(&format!("PERFORM {}", cands[i]), None);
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
        let recv: Vec<String> = order[..k].iter().map(|&i| self.alpha[i].name.clone()).collect();
        let delim = if self.rng.random_bool(0.5) {
            "SPACE".to_string()
        } else {
            let wi = self.rng.random_range(0..WORDS.len());
            format!("ALL \"{}\"", WORDS[wi].chars().next().unwrap())
        };
        self.emit(&format!("UNSTRING {} DELIMITED BY {}", src, delim), None);
        self.emit(&format!("       INTO {}", recv.join(" ")), None);
        self.emit("END-UNSTRING", None);
        let _ = top;
    }

    /// SET <cond-name> TO TRUE
    fn s_set_cond(&mut self, top: bool) {
        if self.conds.is_empty() {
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
        if !self.files {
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
        let para_share = (self.budget / 2).max(1);

        // main logic
        while self.budget > para_share {
            self.stmt(true);
            if self.rng.random_bool(0.05) {
                let i = self.rng.random_range(0..COMMENTS.len());
                self.comment(COMMENTS[i]);
            }
        }
        if !self.lines.iter().any(|l| l.trim_start().starts_with("PERFORM P")) {
            let i = self.rng.random_range(0..self.paras.len());
            let p = self.paras[i].clone();
            self.emit(&format!("PERFORM {}", p), None);
            self.finish(true);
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
        for (name, share) in self.paras.clone().into_iter().zip(shares) {
            self.current_para = Some(name.clone());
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
        }
        self.current_para = None;
    }

    // ---------------------------------------------------------------- driver

    pub fn generate(&mut self, program_id: &str, seed_info: &str) -> String {
        self.pid = program_id.to_string();
        self.build_data();
        self.gen_procedure();
        let mut out: Vec<String> = Vec::new();
        out.push("       IDENTIFICATION DIVISION.".to_string());
        out.push(format!("       PROGRAM-ID. {}.", program_id));
        // NOTE: no AUTHOR paragraph -- it is a GnuCOBOL extension, not
        // standard COBOL, and strict -std= dialects reject it.
        if !seed_info.is_empty() {
            out.push(format!("{}*> {}", " ".repeat(6), seed_info));
        }
        if self.files {
            // GnuCOBOL requires a SELECT for every FD, and the ASSIGN
            // target must be a literal (SELECT f ASSIGN TO f is a
            // "redefinition" error), so the OS file name is <pid>.DAT.
            out.push("       ENVIRONMENT DIVISION.".to_string());
            out.push("       INPUT-OUTPUT SECTION.".to_string());
            out.push("       FILE-CONTROL.".to_string());
            out.push(format!(
                "           SELECT {} ASSIGN TO \"{}.DAT\".",
                self.file_id, self.pid
            ));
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
            out.push("       DATA DIVISION.".to_string());
            out.push("       FILE SECTION.".to_string());
            out.push(format!("       FD {}.", self.file_id));
            out.push(format!(
                "       01 {} PIC X({}).",
                self.file_rec,
                self.rng.random_range(10..31)
            ));
            out.push(format!("       SD {}.", self.s_file));
            out.push(format!("       01 {} PIC X({}).", self.s_rec, 20));
            out.push(format!("       FD {}.", self.s_in));
            out.push(format!("       01 {} PIC X({}).", self.s_in_rec, 20));
            out.push(format!("       FD {}.", self.s_out));
            out.push(format!("       01 {} PIC X({}).", self.s_out_rec, 20));
        } else {
            out.push("       DATA DIVISION.".to_string());
        }
        out.push("       WORKING-STORAGE SECTION.".to_string());
        out.extend(self.decl_lines());
        out.push("       PROCEDURE DIVISION.".to_string());
        out.extend(self.lines.clone());
        out.push("            STOP RUN.".to_string());
        let wrapped: Vec<String> = out.iter().flat_map(|l| Cobsmith::fit(l, 72)).collect();
        format!("{}\n", wrapped.join("\n"))
    }
}

// ------------------------------------------------------------------ checking

fn reserved(word: &str) -> bool {
    const RESERVED: &[&str] = &[
        "ADD", "ALL", "AND", "ASCENDING", "AT", "AUTHOR", "BY", "CALL",
        "CLOSE", "COMPUTE", "COMP-3", "DATA", "DELIMITED", "DIVIDE",
        "DIVISION", "DISPLAY", "ELSE", "END", "END-EVALUATE", "END-IF",
        "END-PERFORM", "END-READ", "END-STRING", "END-UNSTRING", "EQUAL",
        "EVALUATE", "EXIT", "FOR", "FROM", "GIVING", "GREATER",
        "HIGH-VALUES", "IDENTIFICATION", "IF", "INPUT", "INSPECT", "INTO",
        "IS", "KEY", "LESS", "LOW-VALUES", "MOVE", "MULTIPLY", "NOT",
        "OCCURS", "OPEN", "OR", "OTHER", "OUTPUT", "PERFORM", "PIC",
        "PICTURE", "PROCEDURE", "PROGRAM-ID", "READ", "REMAINDER",
        "ROUNDED", "RUN", "SECTION", "SET", "SIZE", "SORT", "SPACE",
        "STOP", "STRING", "SUBTRACT", "TALLYING", "THAN", "THEN", "TIMES",
        "TO", "TRUE", "UNSTRING", "UNTIL", "UP", "USAGE", "USING", "VALUE",
        "VALUES", "VARYING", "WHEN", "WITH", "WORKING-STORAGE", "WRITE",
        "ZERO", "ZEROES", "ZEROS",
    ];
    RESERVED.contains(&word)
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

/// Identifier tokens: `[A-Za-z][A-Za-z0-9-]*`.
fn ident_tokens(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < b.len()
                && (b[i].is_ascii_alphanumeric() || b[i] == b'-')
            {
                i += 1;
            }
            out.push(s[start..i].to_string());
        } else {
            i += 1;
        }
    }
    out
}

/// `^\d{2}\s+([A-Za-z][A-Za-z0-9-]*)` against a stripped line.
fn level_decl(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_digit() || !b[1].is_ascii_digit() {
        return None;
    }
    let mut i = 2;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    if i == 2 || i >= b.len() || !b[i].is_ascii_alphabetic() {
        return None;
    }
    let start = i;
    i += 1;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
        i += 1;
    }
    Some(s[start..i].to_string())
}

/// Structural sanity check: every opened block must be closed.
pub fn check_balance(text: &str) -> Option<String> {
    let mut stack: Vec<(&str, usize)> = Vec::new();
    for (lineno, raw) in text.lines().enumerate() {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let head = s.split_whitespace().next().unwrap_or("").trim_end_matches('.');
        match head {
            "IF" => stack.push(("IF", lineno + 1)),
            "PERFORM" => {
                if s.contains(" UNTIL ") || s.contains(" VARYING ") {
                    stack.push(("PERFORM", lineno + 1));
                }
            }
            "EVALUATE" => stack.push(("EVALUATE", lineno + 1)),
            "STRING" => stack.push(("STRING", lineno + 1)),
            "UNSTRING" => stack.push(("UNSTRING", lineno + 1)),
            "READ" => stack.push(("READ", lineno + 1)),
            "END-IF"
            | "END-PERFORM"
            | "END-EVALUATE"
            | "END-STRING"
            | "END-UNSTRING"
            | "END-READ" => {
                let want = match head {
                    "END-IF" => "IF",
                    "END-PERFORM" => "PERFORM",
                    "END-EVALUATE" => "EVALUATE",
                    "END-UNSTRING" => "UNSTRING",
                    "END-READ" => "READ",
                    _ => "STRING",
                };
                match stack.last() {
                    Some(&(k, _ln)) if k == want => {
                        stack.pop();
                    }
                    _ => return Some(format!("line {}: unexpected {}", lineno + 1, head)),
                }
            }
            _ => {}
        }
    }
    if let Some(&(k, ln)) = stack.last() {
        return Some(format!("unclosed {} opened at line {}", k, ln));
    }
    None
}

/// Replace quoted string literals with spaces (keeps offsets irrelevant here).
fn strip_quotes(s: &str) -> String {
    let mut out = String::new();
    let mut in_q = false;
    for c in s.chars() {
        if c == '\"' {
            in_q = !in_q;
            out.push(' ');
        } else if in_q {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

fn has_div_zero(proc: &str) -> bool {
    let b = proc.as_bytes();
    for i in 0..b.len() {
        if b[i] == b'/' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b'0' {
                let k = j + 1;
                if k >= b.len()
                    || !(b[k].is_ascii_alphanumeric() || b[k] == b'_')
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Full structural validation:
///   1. every IF/PERFORM/EVALUATE/STRING block is closed,
///   2. every identifier used in the PROCEDURE DIVISION is declared,
///   3. no division-by-zero literal survives.
pub fn check_program(text: &str) -> Option<String> {
    if let Some(err) = check_balance(text) {
        return Some(err);
    }

    let mut declared: HashSet<String> = HashSet::new();
    let mut in_proc = false;
    for raw in text.lines() {
        let s = raw.trim();
        if s.starts_with("PROCEDURE DIVISION.") {
            in_proc = true;
            continue;
        }
        let m = level_decl(s);
        if m.is_some() && !in_proc {
            declared.insert(m.unwrap());
        } else if !in_proc {
            // FD/SD file names and level-88 condition names are declared
            // without a level number, so the undeclared-identifier scan
            // needs them too.
            let name = if let Some(rest) = s.strip_prefix("FD ").or_else(|| s.strip_prefix("SD ")) {
                rest.split_whitespace().next().unwrap_or("").trim_end_matches('.')
            } else if let Some(rest) = s.strip_prefix("88 ") {
                rest.split_whitespace().next().unwrap_or("")
            } else {
                ""
            };
            if !name.is_empty()
                && name.chars().next().unwrap().is_ascii_alphabetic()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                declared.insert(name.to_string());
            }
        } else if in_proc
            && raw.starts_with("        ")
            && !raw.starts_with("            ")
        {
            // area-A line in the procedure: a paragraph name (may end in '.')
            let w = s.split_whitespace().next().unwrap_or("").trim_end_matches('.');
            if !w.is_empty()
                && w.chars().next().unwrap().is_ascii_alphabetic()
                && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !reserved(&w.to_uppercase())
            {
                declared.insert(w.to_string());
            }
        }
    }

    let proc_start = text.find("PROCEDURE DIVISION.")?;
    let proc = strip_quotes(&text[proc_start..]);
    for (idx, raw) in proc.lines().enumerate() {
        if idx == 0 {
            continue;
        }
        let s = raw.trim();
        if s.is_empty() || s.starts_with("*>") {
            continue;
        }
        for tok in ident_tokens(s) {
            let u = tok.to_uppercase();
            if reserved(&u) || declared.contains(&u) {
                continue;
            }
            return Some(format!("undeclared identifier {} in: {}", tok, s));
        }
    }

    if has_div_zero(&proc) {
        return Some("division by zero literal".to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen(seed: u64, stmts: i32) -> String {
        let mut g = Cobsmith::new(seed, stmts, true, true, true);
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

    #[test]
    fn balance_checker_catches_unclosed_if() {
        let bad = "       PROCEDURE DIVISION.\n            IF X\n            STOP RUN.\n";
        assert!(check_balance(bad).is_some());
    }

    #[test]
    fn balance_checker_accepts_balanced() {
        let ok = "       PROCEDURE DIVISION.\n            IF X\n            END-IF\n            STOP RUN.\n";
        assert!(check_balance(ok).is_none());
    }
}
