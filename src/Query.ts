/* eslint-disable @typescript-eslint/no-non-null-assertion */
import type { Query, QueryInstance, World } from "./Types";
import { SparseSet } from "./SparseSet";
import type { Schema } from "./Schema";
import { getEntityCursor } from "./World";
import { $drawing } from "./Internal";
import { workerLink } from "./WorldWorker";

/****************************************************
 *
 * Query
 *
 ****************************************************/

export const queryMap = new Map<string, QueryInstance>();

// Creation order of a query within its world; used to keep cleanup ordering stable in removeEntity.
export const $queryOrder = Symbol("queryOrder");

const $drawQuery = Symbol("drawQuery");

/** The read-only version of a query, for draw systems. */
export const drawQueryOf = (query: QueryInstance): QueryInstance => (query as any)[$drawQuery];

type QueryMasks = Pick<Query, "generations" | "masks">;

/** Copy of a query's entities with pending removals applied, in the order queryCommitRemovals leaves them. */
export const peekQuery = (world: World, q: Query): number[] => {
  const entities = q.dense.slice();
  if (!world["dirtyQueries"].has(q)) return entities;
  const pending = q.toRemove.dense;
  const moved = new Map<number, number>();
  for (let i = pending.length - 1; i >= 0; i--) {
    const eid = pending[i];
    if (!q.has(eid)) continue;
    const index = moved.get(eid) ?? q.sparse[eid];
    // Only on a page, whose worker may have moved it since the list was read.
    if (entities[index] !== eid) continue;
    const last = entities.pop()!;
    if (last === eid) continue;
    entities[index] = last;
    moved.set(last, index);
  }
  return entities;
};

export const defineQuery = (components: (typeof Schema)[]) => {
  const $query = components
    .map((c) => c.type)
    .sort()
    .join("|");
  if (queryMap.has($query)) return queryMap.get($query)!;

  const resolveMasks = (world: World): QueryMasks => {
    const mapComponents = (c: typeof Schema) => {
      const component = world["componentMap"].get(c);
      if (component === undefined) {
        throw new Error(
          `minECS - query ${$query} uses component ${(c && c.type) || String(c)}, which is not registered in this world`,
        );
      }
      return component;
    };

    const generations = components
      .map(mapComponents)
      .map((c) => c.generationId)
      .reduce((a, v) => {
        if (a.includes(v)) return a;
        a.push(v);
        return a;
      }, [] as number[]);

    const reduceBitflags = (
      a: {
        [key: number]: number;
      },
      c: {
        generationId: number;
        bitflag: number;
      }
    ) => {
      if (!a[c.generationId]) a[c.generationId] = 0;
      a[c.generationId] |= c.bitflag;
      return a;
    };
    const masks = components.map(mapComponents).reduce(reduceBitflags, {});
    return { generations, masks };
  };

  const createQuery = (world: World) => {
    const link = workerLink(world);
    const query = Object.assign(link?.createSet($query) ?? SparseSet(), {
      ...resolveMasks(world),
      toRemove: link?.createSet($query) ?? SparseSet(),
      queryKey: $query,
    });
    (query as any)[$queryOrder] = world.queries.size;
    world["queryMap"].set($query, query);
    world.queries.add(query);

    components.forEach((c) => {
      world["componentMap"].get(c)!.queries.push(query);
    });

    for (let eid = 0; eid < getEntityCursor(world); eid++) {
      if (!world["entitySparseSet"].has(eid)) continue;
      const match = queryCheckEntity(world, query, eid);
      if (match) queryAddEntity(query, eid);
    }

    return query;
  };

  // Same result as `q(world)` without creating the query or committing removals.
  const peek = (world: World): number[] => {
    const existing = world["queryMap"].get($query);
    if (existing) return peekQuery(world, existing);

    const masks = resolveMasks(world);
    const entities: number[] = [];
    for (let eid = 0; eid < getEntityCursor(world); eid++) {
      if (world["entitySparseSet"].has(eid) && queryCheckEntity(world, masks, eid)) entities.push(eid);
    }
    return entities;
  };

  const peekHas = (world: World, eid: number): boolean => {
    const existing = world["queryMap"].get($query);
    if (existing) return existing.has(eid) && !(world["dirtyQueries"].has(existing) && existing.toRemove.has(eid));
    return world["entitySparseSet"].has(eid) && queryCheckEntity(world, resolveMasks(world), eid);
  };

  const q = (world: World) => {
    // Drawing must not change the simulation.
    if ((world as any)[$drawing]) return peek(world);

    let q = world["queryMap"].get($query);
    if (!q) {
      q = createQuery(world);
      world["queryMap"].set($query, q);
    }

    commitRemovals(world);

    return q.dense;
  };

  const queryFunc = Object.assign(q, {
    has: (world: World, eid: number) =>
      (world as any)[$drawing] ? peekHas(world, eid) : (world["queryMap"].get($query)?.has(eid) ?? false),
    peek,
  });
  (queryFunc as any)[$drawQuery] = Object.assign((world: World) => peek(world), { has: peekHas, peek });

  queryMap.set($query, queryFunc);

  return queryFunc;
};

const queryCommitRemovals = (q: Query) => {
  for (let i = q.toRemove.dense.length - 1; i >= 0; i--) {
    const eid = q.toRemove.dense[i];
    q.toRemove.remove(eid);
    q.remove(eid);
  }
};

export const commitRemovals = (world: World) => {
  if (!world["dirtyQueries"].size) return;
  world["dirtyQueries"].forEach(queryCommitRemovals);
  world["dirtyQueries"].clear();
};

export const queryRemoveEntity = (world: World, q: Query, eid: number): boolean => {
  if (!q.has(eid) || !q.toRemove.add(eid)) return false;
  world["dirtyQueries"].add(q);
  return true;
};

export const queryAddEntity = (q: Query, eid: number) => {
  q.toRemove.remove(eid);
  return q.add(eid);
};

export const queryCheckEntity = (world: World, q: QueryMasks, eid: number) => {
  const { masks, generations } = q;
  const entityMasks = world.entityMasks;
  for (let i = 0; i < generations.length; i++) {
    const generationId = generations[i];
    const qMask = masks[generationId];
    const eMask = entityMasks[generationId][eid];

    // all
    if (qMask && (eMask & qMask) !== qMask) {
      return false;
    }
  }
  return true;
};
