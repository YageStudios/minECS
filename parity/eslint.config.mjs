import js from "@eslint/js";
import ts from "@typescript-eslint/eslint-plugin";

export default [
  { ignores: ["parity/reports/", "rust/target/"] },
  js.configs.recommended,
  ...ts.configs["flat/strict"].map((config) => ({ ...config, files: ["**/*.ts"] })),
  {
    files: ["**/*.ts"],
    rules: {
      // A trace describes JavaScript property bags and classes at runtime.
      "@typescript-eslint/no-explicit-any": "off",
      "@typescript-eslint/consistent-type-imports": "error",
    },
  },
  {
    files: ["**/*.mjs"],
    languageOptions: {
      globals: {
        Buffer: "readonly",
        console: "readonly",
        process: "readonly",
        URL: "readonly",
        WebAssembly: "readonly",
      },
    },
  },
];
