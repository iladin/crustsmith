#!/usr/bin/env python3
"""Differential structural comparison: cobsmith (Python) vs crustsmith (Rust).

Both generate random COBOL. They are independent implementations with
different grammars (crustsmith is a superset: file I/O, SORT, REDEFINES,
UNSTRING, level-88 ...), so outputs are not identical. This tool compares
*aggregate structural statistics* over the same seed range to catch a port
that drifted semantically -- e.g. a statement type that vanished, block depth
running away, or programs that stopped being well-formed.

Usage:
  python difftest.py --seeds 40 --statements 40 \
      --cobsmith /path/to/cobsmith.py --crustsmith /path/to/crustsmith
"""
import argparse, collections, re, subprocess, sys

# Statement verbs we track. crustsmith may emit a superset; cobsmith a subset.
VERBS = [
    "MOVE", "ADD", "SUBTRACT", "MULTIPLY", "DIVIDE", "COMPUTE", "IF",
    "PERFORM", "DISPLAY", "EVALUATE", "WHEN", "STRING", "UNSTRING",
    "INSPECT", "SET", "OPEN", "READ", "WRITE", "CLOSE", "SORT", "MERGE",
    "CALL", "STOP", "GOBACK", "EXIT",
]
# Scope openers/closers for a depth measure.
OPENERS = re.compile(r"^\s*(IF|EVALUATE|CALL|STRING|UNSTRING)\b|"
                     r"^\s*PERFORM\b(?!.*\bTHROUGH\b)")
CLOSERS = re.compile(r"^\s*END-(IF|EVALUATE|PERFORM|STRING|UNSTRING)\b")


def stats(text):
    lines = text.splitlines()
    verbs = collections.Counter()
    depth = 0
    max_depth = 0
    paragraphs = 0
    for ln in lines:
        s = ln.strip()
        if not s or s.startswith("*>"):
            continue
        up = s.upper()
        for v in VERBS:
            # match the verb as a leading word of a statement
            if re.match(rf"^{v}\b", up):
                verbs[v] += 1
        if CLOSERS.match(ln):
            depth = max(0, depth - 1)
        elif OPENERS.match(ln):
            depth += 1
            max_depth = max(max_depth, depth)
        if re.match(r"^P\d+-\w+\.$", s):
            paragraphs += 1
    return {
        "lines": len(lines),
        "verbs": verbs,
        "max_depth": max_depth,
        "paragraphs": paragraphs,
    }


def run(cmd, seed, statements):
    r = subprocess.run(cmd + ["--seed", str(seed), "--statements", str(statements)],
                       capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return r.stdout


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seeds", type=int, default=40)
    ap.add_argument("--statements", type=int, default=40)
    ap.add_argument("--cobsmith", default="/c/git/cobsmith/cobsmith.py")
    ap.add_argument("--crustsmith", default="target/release/crustsmith.exe")
    ap.add_argument("--python", default=sys.executable)
    a = ap.parse_args()

    cob_cmd = [a.python, a.cobsmith]
    rus_cmd = [a.crustsmith]

    agg = {"cob": collections.Counter(), "rus": collections.Counter()}
    dep = {"cob": [], "rus": []}
    par = {"cob": [], "rus": []}
    lin = {"cob": [], "rus": []}
    cob_ok = rus_ok = 0

    for s in range(1, a.seeds + 1):
        for tag, cmd in (("cob", cob_cmd), ("rus", rus_cmd)):
            text = run(cmd, s, a.statements)
            if text is None:
                continue
            st = stats(text)
            agg[tag].update(st["verbs"])
            dep[tag].append(st["max_depth"])
            par[tag].append(st["paragraphs"])
            lin[tag].append(st["lines"])
            if tag == "cob":
                cob_ok += 1
            else:
                rus_ok += 1

    print(f"seeds={a.seeds} statements={a.statements}  "
          f"cobsmith ok={cob_ok} crustsmith ok={rus_ok}")
    print(f"{'metric':<14}{'cobsmith':>12}{'crustsmith':>12}")
    print(f"{'avg lines':<14}{sum(lin['cob'])/max(1,len(lin['cob'])):>12.1f}"
          f"{sum(lin['rus'])/max(1,len(lin['rus'])):>12.1f}")
    print(f"{'avg depth':<14}{sum(dep['cob'])/max(1,len(dep['cob'])):>12.2f}"
          f"{sum(dep['rus'])/max(1,len(dep['rus'])):>12.2f}")
    print(f"{'avg paras':<14}{sum(par['cob'])/max(1,len(par['cob'])):>12.2f}"
          f"{sum(par['rus'])/max(1,len(par['rus'])):>12.2f}")
    print("\nstatement mix (total occurrences):")
    allv = sorted(set(agg['cob']) | set(agg['rus']), key=lambda v: -(agg['cob'][v] + agg['rus'][v]))
    print(f"{'verb':<12}{'cobsmith':>10}{'crustsmith':>12}")
    for v in allv:
        c, r = agg['cob'][v], agg['rus'][v]
        flag = "  <-- only in crustsmith" if c == 0 and r else ("  <-- MISSING in crustsmith" if r == 0 and c else "")
        print(f"{v:<12}{c:>10}{r:>12}{flag}")

    # Heuristic divergence checks
    problems = []
    core = ["MOVE", "COMPUTE", "IF", "PERFORM", "DISPLAY"]
    for v in core:
        if agg['cob'][v] > 0 and agg['rus'][v] == 0:
            problems.append(f"core verb {v} present in cobsmith but absent in crustsmith")
    if dep['rus'] and max(dep['rus']) > max(dep['cob'] or [0]) + 4:
        problems.append("crustsmith block depth runs away vs cobsmith")
    if problems:
        print("\nDIVERGENCE WARNINGS:")
        for p in problems:
            print("  - " + p)
        sys.exit(1)
    print("\nno divergence warnings: crustsmith covers the cobsmith core and depth is comparable.")


if __name__ == "__main__":
    main()
