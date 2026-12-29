import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { build } from "esbuild";

const n = Number(process.env.MINECS_STRESS_N ?? 4_000_000);
if (!Number.isSafeInteger(n) || n <= 3000 || n > 0xffffffff) throw Error("Expected 3001 or more u32 slots");
const root = resolve("parity/reports/local");
mkdirSync(root, { recursive: true });
const dir = mkdtempSync(root + "/exchange-");

function compare(label, expected, actual) {
  const a = Buffer.from(expected);
  const b = Buffer.from(actual);
  if (a.equals(b)) return;
  let offset = 0;
  while (a[offset] === b[offset]) offset++;
  throw Error(`${label} differs at byte ${offset}, expected ${a[offset]}, got ${b[offset]}`);
}

try {
  const outfile = dir + "/stress.cjs";
  await build({ entryPoints: ["parity/bench/stress.ts"], platform: "node", format: "cjs", bundle: true, outfile });
  const reference = createRequire(import.meta.url)(outfile);
  const { full, delta, final } = reference.produce(n);
  function verifyReceiver(producer, baseline, update) {
    const label = producer + " → TypeScript";
    const result = reference.receive(baseline, update, n, (bytes) => compare(label + " baseline", baseline, bytes));
    compare(label + " after delta", final, result);
    console.log("Verified baseline and post-delta bytes for " + label + ".");
  }
  verifyReceiver("TypeScript", new Uint8Array(full), new Uint8Array(delta));
  writeFileSync(dir + "/ts-full", new Uint8Array(full));
  writeFileSync(dir + "/ts-delta", new Uint8Array(delta));
  execFileSync("cargo", ["bench", "--locked", "--manifest-path", "rust/Cargo.toml", "--bench", "stress"], {
    stdio: "inherit",
    env: { ...process.env, MINECS_STRESS_N: String(n), MINECS_EXCHANGE_DIR: dir },
  });
  const rustFull = readFileSync(dir + "/rust-full");
  const rustDelta = readFileSync(dir + "/rust-delta");
  compare("Full", full, rustFull);
  compare("Delta", delta, rustDelta);
  compare("Final snapshot", final, readFileSync(dir + "/rust-final"));
  verifyReceiver("Rust", rustFull, rustDelta);
  console.log(
    `All four directions matched for ${n} entities. Full ${full.byteLength}, delta ${delta.byteLength}, final ${final.byteLength} bytes.`,
  );
} finally {
  rmSync(dir, { recursive: true, force: true });
}
