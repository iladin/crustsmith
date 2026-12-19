// crustsmith site: drives crustsmith.wasm (site/wasm), the real generator.
// The wasm exports a C-style ABI: generate(seed, statements, flags, dialect)
// or check(len) fill an output buffer; out_ptr()/out_len() locate it.

const FLAG = { NO_TABLES: 0, NO_FILES: 1, NO_REDEFINES: 2, NO_CONDITIONS: 3, NO_SORT: 4, NO_COVERAGE: 5,
  NO_BINARY: 6, NO_GROUP_OCCURS: 7, NO_CALLS: 8, NO_CLASS_NAMES: 9, KNOWN_BUGS: 10, NO_TIER2: 11 };
// The CLI switch for each "off" bit, in the order the CLI's --help lists them.
const SWITCH = [
  [FLAG.NO_TABLES, "--no-tables"], [FLAG.NO_FILES, "--no-files"], [FLAG.NO_REDEFINES, "--no-redefines"],
  [FLAG.NO_CONDITIONS, "--no-conditions"], [FLAG.NO_SORT, "--no-sort"], [FLAG.NO_BINARY, "--no-binary"],
  [FLAG.NO_GROUP_OCCURS, "--no-group-occurs"], [FLAG.NO_CALLS, "--no-calls"],
  [FLAG.NO_CLASS_NAMES, "--no-class-names"], [FLAG.NO_TIER2, "--no-tier2"], [FLAG.NO_COVERAGE, "--no-coverage"],
];
// --compat profiles, as src/main.rs defines them.
const COMPAT = {
  cobol2rust: [FLAG.NO_REDEFINES, FLAG.NO_CONDITIONS, FLAG.NO_SORT, FLAG.NO_BINARY, FLAG.NO_GROUP_OCCURS,
    FLAG.NO_CALLS, FLAG.NO_CLASS_NAMES, FLAG.NO_TIER2],
};
const DIALECTS = ["", "cobol85", "cobol2002", "cobol2014"];

const $ = (id) => document.getElementById(id);
const enc = new TextEncoder();
const dec = new TextDecoder();
let wasm = null;

async function loadWasm() {
  const res = await fetch("crustsmith.wasm");
  if (!res.ok) throw new Error(`crustsmith.wasm: HTTP ${res.status}`);
  const { instance } = WebAssembly.instantiateStreaming
    ? await WebAssembly.instantiateStreaming(res, {}).catch(async () => WebAssembly.instantiate(await (await fetch("crustsmith.wasm")).arrayBuffer(), {}))
    : await WebAssembly.instantiate(await res.arrayBuffer(), {});
  return instance.exports;
}

function readOut() {
  return dec.decode(new Uint8Array(wasm.memory.buffer, wasm.out_ptr(), wasm.out_len()));
}

function generate(seed, statements, flags, dialect) {
  wasm.generate(seed, statements, flags, dialect);
  return readOut();
}

function check(text) {
  const bytes = enc.encode(text);
  const ptr = wasm.input_buf(bytes.length);
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  wasm.check(bytes.length);
  return readOut(); // "" = OK
}

// ---------------------------------------------------------------- highlight

const KEYWORDS = new Set(`ACCEPT ADD AFTER ALL ALSO AND ASCENDING ASSIGN AT BEFORE BINARY BINARY-CHAR BINARY-DOUBLE
BINARY-LONG BINARY-SHORT BY CALL CHARACTERS CLASS CLOSE COMP COMP-3 COMP-5 COMPUTE CONTENT CONVERTING COUNT
DELIMITED DELIMITER DEPENDING DESCENDING DISPLAY DIVIDE ELSE END END-CALL END-COMPUTE END-EVALUATE END-IF
END-PERFORM END-READ END-STRING END-UNSTRING END-WRITE EVALUATE EXIT FALSE FD FILE FILLER FIRST FOR FROM GIVING
GO GOBACK IF IN INITIAL INPUT INSPECT INTO IS KEY LEADING LINKAGE LOW-VALUE LOW-VALUES HIGH-VALUE HIGH-VALUES MOVE
MULTIPLY NOT OCCURS OF OPEN OR OTHER OUTPUT PACKED-DECIMAL PERFORM PIC PICTURE PROGRAM QUOTE QUOTES READ RECORD
RECURSIVE REDEFINES REFERENCE REMAINDER REPLACING ROUNDED RUN SD SELECT SET SIGN SIZE SORT SPACE SPACES STOP
STRING SUBTRACT TALLYING THAN THEN THROUGH THRU TIMES TO TRUE UNSTRING UNTIL USAGE USING VALUE VALUES VARYING
WHEN WITH WRITE ZERO ZEROS ZEROES GREATER LESS EQUAL NUMERIC ALPHABETIC ERROR ON OVERFLOW
ALPHABETIC-UPPER ALPHABETIC-LOWER POSITIVE NEGATIVE`.split(/\s+/));
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

function highlightLine(line) {
  const seq = line.slice(0, 6), ind = line.slice(6, 7), rest = line.slice(7);
  if (ind === "*" || ind === "/" || rest.trimStart().startsWith("*>")) {
    return esc(seq + ind) + `<span class="c">${esc(rest)}</span>`;
  }
  let out = esc(seq + ind), i = 0, first = true, afterPic = false;
  while (i < rest.length) {
    const ch = rest[i];
    if (ch === '"' || ch === "'") {
      let j = rest.indexOf(ch, i + 1);
      j = j < 0 ? rest.length : j + 1;
      out += `<span class="s">${esc(rest.slice(i, j))}</span>`;
      i = j; first = false; continue;
    }
    if (/\s/.test(ch)) { out += ch; i++; continue; }
    if (rest.startsWith("*>", i)) { out += `<span class="c">${esc(rest.slice(i))}</span>`; break; }
    let j = i;
    while (j < rest.length && !/[\s"']/.test(rest[j])) j++;
    let tok = rest.slice(i, j), tail = "";
    if (tok.length > 1 && tok.endsWith(".") && !afterPic) { tail = "."; tok = tok.slice(0, -1); }
    const up = tok.toUpperCase();
    let cls = "";
    if (afterPic) { cls = "p"; afterPic = false; if (tok.endsWith(".")) { tail = "."; tok = tok.slice(0, -1); } }
    else if (first && /^\d\d$/.test(tok)) cls = "l";
    else if (/DIVISION$|SECTION$/.test(up) || up === "DIVISION" || up === "SECTION") cls = "d";
    else if (KEYWORDS.has(up)) { cls = "k"; if (up === "PIC" || up === "PICTURE") afterPic = true; }
    else if (/^[+-]?\d+(\.\d+)?$/.test(tok)) cls = "n";
    out += cls ? `<span class="${cls}">${esc(tok)}</span>${tail}` : esc(tok) + tail;
    i = j; first = false;
  }
  // "IDENTIFICATION DIVISION": colour the word before DIVISION/SECTION too
  return out.replace(/(\S+)(\s+)<span class="d">/g, (m, w, sp) => w.includes("<") ? m : `<span class="d">${w}</span>${sp}<span class="d">`);
}

function highlight(text) {
  return text.replace(/\n$/, "").split("\n").map(highlightLine).join("\n");
}

// ---------------------------------------------------------------- playground

const ui = {
  seed: $("seed"), stmts: $("stmts"), dialect: $("dialect"), compat: $("compat"), knownbugs: $("knownbugs"),
  boxes: [...document.querySelectorAll("[data-flag]")],
};
let current = { text: "", name: "program.cbl", cmd: "" };

function flagsFromUI() {
  let f = 0;
  for (const b of ui.boxes) if (!b.checked) f |= 1 << Number(b.dataset.flag);
  if (ui.knownbugs.checked) f |= 1 << FLAG.KNOWN_BUGS;
  return f;
}

function seedFromUI() {
  let s = Math.floor(Number(ui.seed.value));
  if (!Number.isFinite(s) || s < 0) s = 0;
  if (s > 4294967295) s = 4294967295;
  return s;
}

function commandLine(seed, stmts, flags, dialect) {
  const args = ["crustsmith", "--seed", String(seed)];
  if (stmts !== 40) args.push("--statements", String(stmts));
  if (dialect) args.push("--std", DIALECTS[dialect]);
  let rest = SWITCH.filter(([bit]) => flags & (1 << bit)).map(([bit]) => bit);
  for (const [name, bits] of Object.entries(COMPAT)) {
    if (bits.every((b) => rest.includes(b))) { args.push("--compat", name); rest = rest.filter((b) => !bits.includes(b)); break; }
  }
  for (const [bit, sw] of SWITCH) if (rest.includes(bit)) args.push(sw);
  if (flags & (1 << FLAG.KNOWN_BUGS)) args.push("--known-bugs");
  return args.join(" ");
}

async function sha256(text) {
  if (!crypto.subtle) return "";
  const d = await crypto.subtle.digest("SHA-256", enc.encode(text));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function stat(html, cls = "") { return `<span class="stat ${cls}">${html}</span>`; }

async function render() {
  const seed = seedFromUI(), stmts = Number(ui.stmts.value), flags = flagsFromUI(), dialect = Number(ui.dialect.value);
  $("stmts-out").textContent = stmts;
  const t0 = performance.now();
  const text = generate(seed, stmts, flags, dialect);
  const ms = performance.now() - t0;
  const problem = check(text);
  const lines = text.split("\n").length - 1;
  const programs = (text.match(/^\s+PROGRAM-ID\./gim) || []).length;
  const widest = Math.max(...text.split("\n").map((l) => l.length));
  current.text = text;
  current.name = (text.match(/PROGRAM-ID\.\s+([A-Z0-9-]+)/i) || [, "program"])[1] + ".cbl";
  current.cmd = commandLine(seed, stmts, flags, dialect);
  $("cmdline").textContent = current.cmd;
  $("code").innerHTML = highlight(text);
  $("gutter").textContent = Array.from({ length: lines }, (_, i) => i + 1).join("\n");
  const hash = await sha256(text);
  $("stats").innerHTML =
    (problem ? stat(`check: ${esc(problem)}`, "bad") : stat("✓ --check OK", "ok")) +
    stat(`<b>${lines}</b> lines`) +
    stat(`<b>${programs}</b> program${programs === 1 ? "" : "s"}`) +
    stat(`max col <b>${widest}</b>`) +
    stat(`<b>${ms < 1 ? ms.toFixed(2) : ms.toFixed(1)}</b> ms`) +
    (hash ? `<span class="stat" title="sha256 of the program: compare with crustsmith ... | sha256sum">sha256 <b>${hash.slice(0, 12)}</b>…</span>` : "");
  const q = new URLSearchParams({ seed });
  if (stmts !== 40) q.set("n", stmts);
  if (dialect) q.set("std", DIALECTS[dialect]);
  if (flags) q.set("f", flags.toString(16));
  history.replaceState(null, "", `#${q}`);
}

function applyHash() {
  const q = new URLSearchParams(location.hash.slice(1));
  if (!q.has("seed")) return false;
  ui.seed.value = q.get("seed");
  if (q.has("n")) ui.stmts.value = q.get("n");
  ui.dialect.value = String(Math.max(0, DIALECTS.indexOf(q.get("std") || "")));
  const f = parseInt(q.get("f") || "0", 16) || 0;
  for (const b of ui.boxes) b.checked = !(f & (1 << Number(b.dataset.flag)));
  ui.knownbugs.checked = !!(f & (1 << FLAG.KNOWN_BUGS));
  syncCompat();
  return true;
}

function syncCompat() {
  const f = flagsFromUI();
  ui.compat.value = Object.entries(COMPAT).find(([, bits]) => bits.every((b) => f & (1 << b)))?.[0] || "";
}

function toast(msg) {
  let t = document.querySelector(".toast");
  if (!t) { t = document.createElement("div"); t.className = "toast"; document.body.append(t); }
  t.textContent = msg; t.classList.add("show");
  clearTimeout(t._h); t._h = setTimeout(() => t.classList.remove("show"), 1400);
}

async function copy(text, msg) {
  try { await navigator.clipboard.writeText(text); toast(msg); } catch { toast("Copy failed: select the text instead"); }
}

function wirePlayground() {
  let pending = 0;
  const go = () => { cancelAnimationFrame(pending); pending = requestAnimationFrame(render); };
  for (const el of [ui.seed, ui.stmts, ui.dialect, ui.knownbugs]) el.addEventListener("input", go);
  for (const b of ui.boxes) b.addEventListener("change", () => { syncCompat(); go(); });
  ui.compat.addEventListener("change", () => {
    const bits = COMPAT[ui.compat.value];
    for (const b of ui.boxes) {
      const bit = Number(b.dataset.flag);
      if (bits) { if (bits.includes(bit)) b.checked = false; }
      else if (Object.values(COMPAT).flat().includes(bit)) b.checked = true;
    }
    go();
  });
  $("dice").onclick = () => { ui.seed.value = Math.floor(Math.random() * 2 ** 30); go(); };
  $("prev").onclick = () => { ui.seed.value = Math.max(0, seedFromUI() - 1); go(); };
  $("next").onclick = () => { ui.seed.value = seedFromUI() + 1; go(); };
  $("copy").onclick = () => copy(current.text, "Program copied");
  $("share").onclick = () => copy(location.href, "Link copied");
  $("download").onclick = () => {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([current.text], { type: "text/plain" }));
    a.download = current.name; a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  window.addEventListener("hashchange", () => { if (applyHash()) go(); });
}

// ---------------------------------------------------------------- hero typer

function heroTyper() {
  const seeds = [42, 1729, 8086, 360, 2014, 1959];
  const el = $("hero-code");
  const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
  let k = 0;
  const run = () => {
    const seed = seeds[k++ % seeds.length];
    $("hero-seed").textContent = seed;
    const lines = generate(seed, 30, 0, 0).split("\n").slice(0, 40);
    if (reduce) { el.innerHTML = highlight(lines.join("\n")); setTimeout(run, 6000); return; }
    let n = 0;
    const step = () => {
      n++;
      el.innerHTML = highlight(lines.slice(0, n).join("\n")) + '<span class="cursor"></span>';
      if (n < lines.length) setTimeout(step, 55); else setTimeout(run, 3500);
    };
    step();
  };
  run();
}

// ---------------------------------------------------------------- coverage

const VERBS = ["MOVE", "DISPLAY", "PERFORM", "IF", "ADD", "SUBTRACT", "MULTIPLY", "DIVIDE", "COMPUTE", "EVALUATE",
  "STRING", "UNSTRING", "INSPECT", "SET", "OPEN", "READ", "WRITE", "CLOSE", "SORT", "CALL", "GO"];

function countVerbs(text, into) {
  let inProc = false;
  for (const raw of text.split("\n")) {
    const body = raw.slice(7).trim().toUpperCase();
    if (body.startsWith("PROCEDURE DIVISION")) { inProc = true; continue; }
    if (body.startsWith("IDENTIFICATION DIVISION")) { inProc = false; continue; }
    if (!inProc || body.startsWith("*>")) continue;
    const verb = body.split(/[\s.]/, 1)[0];
    if (verb in into) into[verb]++;
  }
}

function runCoverage() {
  const n = Number($("cov-n").value), s = Number($("cov-s").value);
  const on = Object.fromEntries(VERBS.map((v) => [v, 0])), off = { ...on };
  const t0 = performance.now();
  let bytes = 0;
  for (let seed = 1; seed <= n; seed++) {
    const a = generate(seed, s, 0, 0); countVerbs(a, on); bytes += a.length;
    const b = generate(seed, s, 1 << FLAG.NO_COVERAGE, 0); countVerbs(b, off); bytes += b.length;
  }
  const ms = performance.now() - t0;
  const totOn = Object.values(on).reduce((x, y) => x + y, 0), totOff = Object.values(off).reduce((x, y) => x + y, 0);
  const rows = VERBS.map((v) => ({ v, on: on[v] / totOn, off: off[v] / totOff })).sort((a, b) => b.off - a.off);
  const max = Math.max(...rows.flatMap((r) => [r.on, r.off]));
  const pct = (x) => (100 * x).toFixed(x < 0.01 ? 2 : 1) + "%";
  $("chart").innerHTML = rows.map((r) => {
    const ratio = r.off ? r.on / r.off : 0;
    const delta = r.off ? `<span class="${ratio >= 1 ? "up" : "down"}">${ratio >= 1 ? "×" + ratio.toFixed(1) : "×" + ratio.toFixed(2)}</span>` : "";
    return `<div class="row"><span class="lbl">${r.v === "GO" ? "GO TO" : r.v}</span>
      <span class="bars"><span class="bar on" style="width:0" data-w="${(100 * r.on) / max}"></span><span class="bar off" style="width:0" data-w="${(100 * r.off) / max}"></span></span>
      <span class="num"><b>${pct(r.on)}</b> vs ${pct(r.off)} ${delta}</span></div>`;
  }).join("");
  requestAnimationFrame(() => document.querySelectorAll(".bar").forEach((b) => (b.style.width = b.dataset.w + "%")));
  const rate = Math.round((2 * n) / (ms / 1000));
  $("cov-meta").textContent = `${2 * n} programs, ${(bytes / 1e6).toFixed(1)} MB of COBOL in ${Math.round(ms)} ms (${rate.toLocaleString()} programs/s in your browser)`;
}

function verbChips() {
  const forms = ["MOVE", "ADD", "SUBTRACT", "MULTIPLY", "DIVIDE … GIVING / REMAINDER", "COMPUTE", "IF / ELSE", "EVALUATE / WHEN OTHER",
    "PERFORM para", "PERFORM … THRU", "PERFORM VARYING", "PERFORM UNTIL", "GO TO", "CALL … USING", "BY REFERENCE / BY CONTENT",
    "GOBACK", "EXIT PROGRAM", "STOP RUN", "DISPLAY", "STRING", "UNSTRING", "INSPECT … TALLYING", "SET … TO TRUE",
    "OPEN", "READ … AT END", "WRITE", "CLOSE", "SORT … USING … GIVING", "SECTIONs", "EXIT paragraphs", "class conditions"];
  $("verbs").innerHTML = forms.map((f) => `<code>${esc(f)}</code>`).join("");
}

// ---------------------------------------------------------------- boot

verbChips();
loadWasm().then((exports) => {
  wasm = exports;
  applyHash();
  wirePlayground();
  render();
  heroTyper();
  $("cov-run").onclick = runCoverage;
  runCoverage();
}).catch((err) => {
  const msg = `The playground needs WebAssembly, and crustsmith.wasm did not load (${err.message}).`;
  $("code").textContent = msg;
  $("hero-code").textContent = msg;
  $("chart").textContent = msg;
});
