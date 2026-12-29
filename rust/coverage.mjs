// Uses the LLVM shipped with the active Rust compiler. No global Cargo plugin is needed.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL(".", import.meta.url)));
function run(command, args, env = process.env) {
  try {
    return execFileSync(command, args, {
      encoding: "utf8",
      env,
      maxBuffer: 32 * 1024 * 1024,
      stdio: ["ignore", "pipe", "inherit"],
    });
  } catch (error) {
    if (error.stdout)
      console.error(
        error.stdout
          .split("\n")
          .filter((line) => !line.startsWith('{"reason"'))
          .join("\n"),
      );
    throw Error(error.message);
  }
}
const host = run("rustc", ["-vV"]).match(/^host: (.+)$/m)[1];
const bin = join(run("rustc", ["--print", "sysroot"]).trim(), "lib", "rustlib", host, "bin");
const target = resolve("target/coverage");
mkdirSync(target, { recursive: true });
const runDir = mkdtempSync(join(target, "run-"));
try {
  const log = run("cargo", ["test", "--locked", "--workspace", "--tests", "--message-format=json-render-diagnostics"], {
    ...process.env,
    CARGO_TARGET_DIR: target,
    RUSTFLAGS: "-C instrument-coverage",
    LLVM_PROFILE_FILE: join(runDir, "%p-%m.profraw"),
  });
  const objects = log
    .split("\n")
    .filter((line) => line.startsWith('{"reason":"compiler-artifact"'))
    .map((line) => JSON.parse(line))
    .filter((artifact) => artifact.profile.test && artifact.executable)
    .flatMap((artifact) => ["-object", artifact.executable]);
  if (!objects.length) throw Error("Cargo did not report any test executables");
  const profile = join(runDir, "tests.profdata");
  const files = readdirSync(runDir)
    .filter((file) => file.endsWith(".profraw"))
    .map((file) => join(runDir, file));
  run(join(bin, "llvm-profdata"), ["merge", "-sparse", ...files, "-o", profile]);
  const crates = ["minecs", "minecs-codegen", "minecs-interop"];
  const args = ["--instr-profile=" + profile, ...objects, "--sources", ...crates.map((name) => `crates/${name}/src`)];
  const cov = join(bin, "llvm-cov");
  process.stdout.write(run(cov, ["report", ...args]));
  const result = JSON.parse(run(cov, ["export", "-summary-only", ...args])).data[0];
  for (const crate of crates) {
    const lines = result.files.filter((f) => f.filename.includes("/" + crate + "/src/")).map((f) => f.summary.lines);
    const total = lines.reduce((s, item) => s + item.count, 0);
    const covered = lines.reduce((s, item) => s + item.covered, 0);
    if (!total) throw Error("Missing coverage data for " + crate);
    console.log(crate, "line coverage", ((100 * covered) / total).toFixed(2) + "%", "(" + covered + "/" + total + ")");
    if (covered / total < 0.8) process.exitCode = 1;
  }
} finally {
  rmSync(runDir, { recursive: true });
}
