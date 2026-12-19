//! crustsmith for the browser: the real generator, compiled to
//! `wasm32-unknown-unknown`, behind a tiny C-style ABI (no wasm-bindgen, no
//! JavaScript glue to keep in sync). The page calls `generate` or `check`,
//! then reads `out_len()` bytes of UTF-8 at `out_ptr()`.
//!
//! `generate` builds the generator exactly the way the `crustsmith` CLI does
//! (src/main.rs), so a seed in the browser gives the same program as
//! `crustsmith --seed N` with the same switches.

use crustsmith::{check_program, Cobsmith, Dialect, Feature, TIER2};
use std::cell::RefCell;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

// Bits of `flags`: a set bit turns a part of the grammar OFF (or, for
// KNOWN_BUGS, on), mirroring the CLI's switches.
pub const NO_TABLES: u32 = 1 << 0;
pub const NO_FILES: u32 = 1 << 1;
pub const NO_REDEFINES: u32 = 1 << 2;
pub const NO_CONDITIONS: u32 = 1 << 3;
pub const NO_SORT: u32 = 1 << 4;
pub const NO_COVERAGE: u32 = 1 << 5;
pub const NO_BINARY: u32 = 1 << 6;
pub const NO_GROUP_OCCURS: u32 = 1 << 7;
pub const NO_CALLS: u32 = 1 << 8;
pub const NO_CLASS_NAMES: u32 = 1 << 9;
pub const KNOWN_BUGS: u32 = 1 << 10;
pub const NO_TIER2: u32 = 1 << 11;

fn set_out(s: String) {
    OUT.with(|o| *o.borrow_mut() = s.into_bytes());
}

#[no_mangle]
pub extern "C" fn out_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn out_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

/// Reserve `len` bytes for the page to copy text into (for `check`).
#[no_mangle]
pub extern "C" fn input_buf(len: usize) -> *mut u8 {
    INPUT.with(|i| {
        let mut v = i.borrow_mut();
        v.clear();
        v.resize(len, 0);
        v.as_mut_ptr()
    })
}

/// One program for `seed`, like `crustsmith --seed <seed> --statements <n>`.
/// `dialect`: 0 = GnuCOBOL default, 1 = cobol85, 2 = cobol2002, 3 = cobol2014.
#[no_mangle]
pub extern "C" fn generate(seed: f64, statements: i32, flags: u32, dialect: u32) {
    let seed = if seed.is_finite() && seed >= 0.0 { seed as u64 } else { 0 };
    let has = |bit: u32| flags & bit != 0;
    let std = match dialect {
        1 => Some("cobol85"),
        2 => Some("cobol2002"),
        3 => Some("cobol2014"),
        _ => None,
    };
    let mut gen = Cobsmith::new(
        seed,
        statements.clamp(1, 2000),
        !has(NO_TABLES),
        !has(NO_FILES),
        !has(NO_REDEFINES),
        !has(NO_CONDITIONS),
        !has(NO_SORT),
        !has(NO_COVERAGE),
    )
    .with_dialect(Dialect::from_std(std))
    .with_known_bugs(has(KNOWN_BUGS));
    for (bit, f) in [
        (NO_BINARY, Feature::Binary),
        (NO_GROUP_OCCURS, Feature::GroupOccurs),
        (NO_CALLS, Feature::Calls),
        (NO_CLASS_NAMES, Feature::ClassNames),
    ] {
        if has(bit) {
            gen = gen.without(f);
        }
    }
    if has(NO_TIER2) {
        for f in TIER2 {
            gen = gen.without(f);
        }
    }
    let tail = gen.rand_tail();
    let pid = format!("COBRAND-{:08}-{}", seed, tail);
    set_out(gen.generate(&pid, &format!("crustsmith seed={}", seed)));
}

/// Structural check of the `len` bytes written to `input_buf`: empty output
/// means OK, otherwise the checker's complaint (like `crustsmith --check`).
#[no_mangle]
pub extern "C" fn check(len: usize) {
    let text = INPUT.with(|i| {
        let v = i.borrow();
        String::from_utf8_lossy(&v[..len.min(v.len())]).into_owned()
    });
    set_out(check_program(&text).unwrap_or_default());
}
