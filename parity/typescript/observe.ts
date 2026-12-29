import { type World, hasComponent } from "../../src/index";
import { encode } from "./values";

export function observe(w: World) {
  const seen = new Map<object, number>();
  const ids = Array.from({ length: w.entityCursor }, (_, eid) => eid);
  return {
    frame: encode(w.frame),
    cursor: w.entityCursor,
    size: w.size,
    bitflag: w.bitflag,
    entities: [...w.entitySparseSet.dense],
    removed: [...w.removed],
    components: [...w.componentMap.values()].map((c) => ({
      name: c.type,
      generation: c.generationId,
      bitflag: c.bitflag,
      members: ids.filter((eid) => hasComponent(w, c.schema, eid)),
      // Accessor reads would mark returned objects and arrays dirty and change later deltas.
      values: Object.fromEntries(
        Object.keys(c.store).map((key) => [key, ids.map((eid) => encode(c.store[key][eid], seen))]),
      ),
    })),
    queries: [...w.queryMap.values()].map((q) => ({
      name: q.queryKey,
      generations: [...q.generations],
      masks: { ...q.masks },
      entities: [...q.dense],
      pending: [...q.toRemove.dense],
      dirty: w.dirtyQueries.has(q),
    })),
    timing: w.timing && w.timing.systems.map((s) => [s.name, s.totalCalls]),
  };
}
