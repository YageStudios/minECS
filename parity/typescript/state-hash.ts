import { SerialMode, serializeWorld, type World } from "../../src/index";

// Match engine/game/StateHash.ts at YageStudios/yage e0be865. In particular,
// queryOrder survives this projection if minECS emitted it for numeric names.
export function hashWorldState(world: World) {
  const state = { ...serializeWorld(SerialMode.JSON, world), queryMap: {}, dirtyQueries: [] };
  const bytes = new TextEncoder().encode(JSON.stringify(state));
  let first = 0x811c9dc5;
  let second = 0x9747b28c;
  for (const byte of bytes) {
    first = Math.imul(first ^ byte, 0x01000193);
    second = Math.imul(second ^ byte, 0x85ebca6b);
  }
  return [first, second].map((lane) => (lane >>> 0).toString(16).padStart(8, "0")).join("");
}
