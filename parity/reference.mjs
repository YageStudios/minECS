import { createRequire } from "node:module";
import { compileFunction } from "node:vm";
import { fileURLToPath } from "node:url";
import { build } from "vite";

const require = createRequire(import.meta.url);

export async function compileReference() {
  const entry = fileURLToPath(new URL("./typescript/runner.ts", import.meta.url));
  const output = await build({
    configFile: false,
    logLevel: "error",
    build: {
      write: false,
      minify: false,
      lib: { entry, formats: ["cjs"] },
      rollupOptions: { external: ["ajv", "js-base64", /^lodash\//] },
    },
  });
  const chunk = output[0].output.find((file) => file.isEntry);
  // Registries and caches in minECS are module globals. Re-instantiate the reference
  // for every trace, including minimization attempts, without editing src/ or using dist/.
  const load = compileFunction(chunk.code, ["exports", "require"], { filename: entry });
  return () => {
    const exports = {};
    load(exports, require);
    return exports.runner();
  };
}
