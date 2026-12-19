// The playground must give the same program as the CLI. Usage:
//   node site/test-parity.mjs _site/crustsmith.wasm target/release/crustsmith
import fs from "fs";
import { execFileSync } from "child_process";

const [wasmPath, bin] = process.argv.slice(2);
const { instance } = await WebAssembly.instantiate(fs.readFileSync(wasmPath), {});
const e = instance.exports;
const read = () => new TextDecoder().decode(new Uint8Array(e.memory.buffer, e.out_ptr(), e.out_len()));
const bit = (...b) => b.reduce((f, x) => f | (1 << x), 0);

// [seed, statements, flags, dialect, CLI arguments] (flag bits: site/wasm/src/lib.rs)
const cases = [
  [42, 40, 0, 0, []],
  [7, 60, 0, 1, ["--std", "cobol85"]],
  [123456, 80, bit(2, 3, 4, 6, 7, 8, 9, 11), 2, ["--compat", "cobol2rust", "--std", "cobol2002"]],
  [314, 60, bit(11), 0, ["--no-tier2"]],
  [99, 30, bit(0, 1, 5), 3, ["--no-tables", "--no-files", "--no-coverage", "--std", "cobol2014"]],
  [1073741823, 200, bit(10), 0, ["--known-bugs"]],
];
for (let s = 1; s <= 25; s++) cases.push([s, 40, 0, 0, []]);

let bad = 0;
for (const [seed, n, flags, dialect, args] of cases) {
  e.generate(seed, n, flags, dialect);
  const web = read();
  const cli = execFileSync(bin, ["--seed", String(seed), "--statements", String(n), ...args]).toString();
  const bytes = new TextEncoder().encode(web);
  new Uint8Array(e.memory.buffer, e.input_buf(bytes.length), bytes.length).set(bytes);
  e.check(bytes.length);
  const problem = read();
  if (web !== cli || problem) {
    bad++;
    console.log(`seed ${seed} ${args.join(" ")}: ${web !== cli ? "differs from the CLI" : "check: " + problem}`);
  }
}
console.log(`${cases.length - bad}/${cases.length} seeds: playground output matches the CLI and passes --check`);
process.exit(bad ? 1 : 0);
