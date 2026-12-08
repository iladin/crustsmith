//! End-to-end fuzz: generate -> structural check -> GnuCOBOL compile -> run.
//!
//! Usage:
//!   crustsmith-fuzz [N] [start] [--gnucobol <root>]
//!
//! N defaults to 100, start to 1. The GnuCOBOL install root (the directory
//! containing bin/cobc.exe) is taken from --gnucobol or $GNUCOBOL_ROOT; if
//! neither is set, `cobc` must be on PATH.

use crustsmith::{check_program, Cobsmith};
use rand::{Rng, SeedableRng};
use std::io;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    use std::sync::{Arc, Mutex};
    let child = Arc::new(Mutex::new(Some(cmd.spawn()?)));
    let c2 = Arc::clone(&child);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut g = c2.lock().unwrap();
        let out = g.take().unwrap().wait_with_output();
        let _ = tx.send(out);
    });
    match rx.recv_timeout(timeout) {
        Ok(r) => r,
        Err(_) => {
            if let Ok(mut g) = child.lock() {
                if let Some(c) = g.as_mut() {
                    let _ = c.kill();
                }
            }
            Err(io::Error::new(io::ErrorKind::TimedOut, "timed out"))
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut n: usize = 100;
    let mut start: u64 = 1;
    let mut gnucobol_root: Option<String> = None;
    // parse: positional numbers in order (N, then start), plus --gnucobol
    let mut nums: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--gnucobol" {
            gnucobol_root = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if let Ok(v) = args[i].parse::<usize>() {
            nums.push(v);
        }
        i += 1;
    }
    if let Some(v) = nums.first() {
        n = *v;
    }
    if let Some(v) = nums.get(1) {
        start = *v as u64;
    }
    if gnucobol_root.is_none() {
        gnucobol_root = std::env::var("GNUCOBOL_ROOT").ok();
    }

    // locate cobc and build the environment
    let root = gnucobol_root.clone();
    let (cobc, env) = match &root {
        Some(r) => {
            let bin = std::path::Path::new(r).join("bin").join("cobc.exe");
            if !bin.exists() {
                eprintln!("no cobc.exe under {}", r);
                std::process::exit(2);
            }
            let mut env = std::env::vars_os().collect::<std::collections::HashMap<_, _>>();
            // Windows env keys are case-insensitive; keep a single PATH entry
            // that includes the GnuCOBOL bin dir (needed at compile time and
            // for the runtime DLLs of the generated executables).
            let path_key = env
                .keys()
                .find(|k| k.to_string_lossy().to_uppercase() == "PATH")
                .cloned()
                .unwrap_or_else(|| std::ffi::OsString::from("Path"));
            let old = env.remove(&path_key).unwrap_or_default();
            // NOTE: join with ';' explicitly -- PathBuf::push would append
            // the old PATH as a backslash-separated subpath instead.
            let mut new_path = std::path::Path::new(r).join("bin").to_string_lossy().to_string();
            if !old.as_os_str().is_empty() {
                new_path.push(';');
                new_path.push_str(&old.to_string_lossy());
            }
            env.insert(path_key, std::ffi::OsString::from(new_path));
            env.insert("COB_CONFIG_DIR".into(), format!("{}/share/gnucobol/config", r).into());
            env.insert("COB_COPY_DIR".into(), format!("{}/share/gnucobol/copy", r).into());
            env.insert("COB_LIBRARY_PATH".into(), format!("{}/lib", r).into());
            (bin, env)
        }
        None => (std::path::PathBuf::from("cobc"), std::env::vars_os().collect::<std::collections::HashMap<_, _>>()),
    };

    let work = std::env::temp_dir().join(format!("crustfuzz-{}", std::process::id()));
    std::fs::create_dir_all(&work).expect("cannot create work dir");

    let mut ok = 0;
    let mut cfail = 0;
    let mut rfail = 0;
    let mut to = 0;
    let t0 = Instant::now();
    for seed in start..start + n as u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let stmts = [10, 25, 40, 80, 150, 300][rng.random_range(0..6)];
        let tables = rng.random::<f64>() < 0.85;
        let mut gen = Cobsmith::new(seed, stmts as i32, tables);
        let text = gen.generate(&format!("COBRAND-{:08}", seed), &format!("seed={}", seed));
        let cbl = work.join(format!("p{}.cbl", seed));
        std::fs::write(&cbl, &text).expect("write cbl");
        if let Some(err) = check_program(&text) {
            println!("seed {}: STRUCT {}", seed, err);
            cfail += 1;
            continue;
        }
        let exe = work.join(format!("p{}.exe", seed));
        let mut c = Command::new(&cobc);
        c.arg("-x").arg("-o").arg(&exe).arg(&cbl);
        c.env_clear();
        for (k, v) in &env {
            c.env(k, v);
        }
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        match run_with_timeout(&mut c, Duration::from_secs(120)) {
            Err(e) => {
                cfail += 1;
                println!("seed {}: COMPILE error: {}", seed, e);
                continue;
            }
            Ok(out) => {
                if !out.status.success() {
                    cfail += 1;
                    let so = String::from_utf8_lossy(&out.stdout);
                    let se = String::from_utf8_lossy(&out.stderr);
                    println!("seed {}: COMPILE\n{}{}", seed, &so[..so.len().min(600)], &se[..se.len().min(600)]);
                    continue;
                }
            }
        }
        ok += 1;
        let mut r = Command::new(&exe);
        r.env_clear();
        for (k, v) in &env {
            r.env(k, v);
        }
        r.stdout(Stdio::piped()).stderr(Stdio::piped());
        match run_with_timeout(&mut r, Duration::from_secs(15)) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                to += 1;
                println!("seed {}: TIMEOUT (run exceeded 15s)", seed);
            }
            Err(e) => {
                rfail += 1;
                println!("seed {}: RUN error: {}", seed, e);
            }
            Ok(out) => {
                if !out.status.success() {
                    rfail += 1;
                    let se = String::from_utf8_lossy(&out.stderr);
                    println!("seed {}: RUN rc={} {}", seed, out.status.code().unwrap_or(-1), &se[..se.len().min(200)]);
                }
            }
        }
    }
    println!(
        "\nOK={} COMPILE_FAIL={} RUN_FAIL={} TIMEOUT={} / {} in {:.1}s",
        ok, cfail, rfail, to, n, t0.elapsed().as_secs_f64()
    );
    if cfail + rfail + to > 0 {
        std::process::exit(1);
    }
}
