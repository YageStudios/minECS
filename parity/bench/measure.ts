declare const process: { argv: string[]; resourceUsage(): { maxRSS: number } };
export const n = Number(process.argv[2]);
const samples = Number(process.argv[3]);
const warm = Number(process.argv[4]);
let row: Record<string, number> = {};
export function measure<T>(name: string, fn: () => T): T {
  const start = performance.now();
  const result = fn();
  row[name] = performance.now() - start;
  return result;
}
function checksum(bytes: ArrayBuffer) {
  let value = 0;
  for (const byte of new Uint8Array(bytes)) value = (Math.imul(31, value) + byte) >>> 0;
  return value;
}

export function sample(fn: () => { full: ArrayBuffer; delta: ArrayBuffer }) {
  for (let i = -warm; i < samples; i++) {
    row = {};
    const { full, delta } = fn();
    if (i >= 0)
      console.log(
        JSON.stringify({
          row,
          full: full.byteLength,
          delta: delta.byteLength,
          checks: [checksum(full), checksum(delta)],
          rss: process.resourceUsage().maxRSS,
        }),
      );
  }
}
