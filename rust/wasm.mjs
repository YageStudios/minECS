// Run the same assertion-bearing examples on bare WebAssembly. Neither
// example may import a runtime, a clock, or platform-specific host functions.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const output = execFileSync(
  "cargo",
  [
    "build",
    "--locked",
    "--release",
    "--target",
    "wasm32-unknown-unknown",
    "-p",
    "minecs",
    "--examples",
    "--message-format=json-render-diagnostics",
  ],
  { cwd: fileURLToPath(new URL(".", import.meta.url)), encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
);
const artifacts = output.trim().split("\n").map(JSON.parse);
for (const name of ["generated", "handwritten"]) {
  const artifact = artifacts.find((a) => a.target?.kind.includes("example") && a.target.name === name && a.executable);
  assert.ok(artifact, `Missing WebAssembly example ${name}`);
  const module = await WebAssembly.compile(await readFile(artifact.executable));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  const instance = await WebAssembly.instantiate(module);
  assert.equal(instance.exports.main(0, 0), 0);
  console.log(`Passed ${name} on WebAssembly without host imports`);
}
