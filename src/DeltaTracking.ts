/* eslint-disable @typescript-eslint/no-non-null-assertion */
import type { Store } from "./Storage";
import type { World } from "./Types";
import { $capacity, $deltaDirtyState, $deltaHolder } from "./Internal";

export { $deltaDirtyState };

export type DirtyBucket = {
  marks: Uint32Array;
  /** Kept at its largest size, only the first `count` are pending. */
  ids: Uint32Array;
  count: number;
  epoch: number;
};

/** Pending changes of one delta serializer. `null` means every id. */
export type DeltaConsumer = {
  dirty: Map<Store, Uint32Array | null>;
  entities: Uint32Array | null;
  /** Set when a snapshot is loaded: every id of every column is compared. */
  resync: boolean;
  /** Set when a full payload is written: whoever loads it differs from the shadows in the pending ids. */
  resend: boolean;
};

export type DeltaDirtyState = {
  /** Per column (or tag store), entities whose value may have changed. */
  dirtyProps: Map<Store, DirtyBucket>;
  /** Entities whose component masks may have changed. */
  entities: DirtyBucket;
  /** Weak, so dropped serializers can be collected. */
  consumers: { deref(): DeltaConsumer | undefined }[];
};

/**
 * Plain, stable-shaped holder for the tracking state, so component setters check `holder.state`
 * through a closure instead of reading the world on every write.
 */
export type DeltaHolder = { state: DeltaDirtyState | undefined };

type TrackableWorld = World & {
  [$deltaDirtyState]?: DeltaDirtyState;
  [$deltaHolder]?: DeltaHolder;
};

export const getDeltaHolder = (world: World): DeltaHolder => {
  const trackableWorld = world as TrackableWorld;
  return trackableWorld[$deltaHolder] || (trackableWorld[$deltaHolder] = { state: trackableWorld[$deltaDirtyState] });
};

export const getState = (world: World): DeltaDirtyState | undefined => {
  return getDeltaHolder(world).state;
};

// world.size can shrink and grow back when payloads are loaded, the stores do not.
const capacityOf = (world: World): number => (world as any)[$capacity] ?? world.size;

const NO_IDS = new Uint32Array(0);

const createBucket = (world: World): DirtyBucket => ({
  marks: new Uint32Array(capacityOf(world)),
  ids: new Uint32Array(64),
  count: 0,
  epoch: 1,
});

export const activateDeltaDirtyTracking = (world: World) => {
  const holder = getDeltaHolder(world);
  if (!holder.state) {
    holder.state = { dirtyProps: new Map<Store, DirtyBucket>(), entities: createBucket(world), consumers: [] };
    // Mirrored on the world for anything that still reads the symbol directly.
    (world as TrackableWorld)[$deltaDirtyState] = holder.state;
  }
};

/** Empties a bucket and returns its ids. */
export const drainBucket = (bucket: DirtyBucket): Uint32Array => {
  const ids = bucket.ids.slice(0, bucket.count);
  bucket.count = 0;
  bucket.epoch++;
  if (bucket.epoch === 0) {
    bucket.marks.fill(0);
    bucket.epoch = 1;
  }
  return ids;
};

export const clearDeltaDirtyTracking = (world: World) => {
  const state = getState(world);
  if (state) {
    state.dirtyProps.forEach(drainBucket);
    drainBucket(state.entities);
  }
};

/** Returns (creating on first use) the dirty bucket for one column. Buckets live as long as the state. */
export const getDirtyBucket = (state: DeltaDirtyState, world: World, propStore: Store): DirtyBucket => {
  let bucket = state.dirtyProps.get(propStore);
  if (!bucket) {
    bucket = createBucket(world);
    state.dirtyProps.set(propStore, bucket);
  }
  return bucket;
};

const growBucket = (bucket: DirtyBucket) => {
  const grown = new Uint32Array(bucket.ids.length * 2);
  grown.set(bucket.ids);
  bucket.ids = grown;
};

export const markBucket = (bucket: DirtyBucket, eid: number) => {
  if (bucket.marks[eid] !== bucket.epoch) {
    bucket.marks[eid] = bucket.epoch;
    if (bucket.count === bucket.ids.length) growBucket(bucket);
    bucket.ids[bucket.count++] = eid;
  }
};

export const markDeltaDirty = (world: World, propStore: Store, eid: number) => {
  const state = getState(world);
  if (!state) return;
  markBucket(getDirtyBucket(state, world, propStore), eid);
};

export const markMaskDirty = (world: World, eid: number) => {
  const state = getDeltaHolder(world).state;
  if (state) markBucket(state.entities, eid);
};

const liveConsumers = (state: DeltaDirtyState): DeltaConsumer[] => {
  const live: DeltaConsumer[] = [];
  const refs = state.consumers;
  for (let i = refs.length - 1; i >= 0; i--) {
    const consumer = refs[i].deref();
    if (consumer) live.push(consumer);
    else refs.splice(i, 1);
  }
  return live;
};

// `ids` is shared between consumers, so it is never appended to. Falls back to every id (null) once the
// list outgrows the world.
const append = (pending: Uint32Array | null | undefined, ids: Uint32Array, capacity: number) => {
  if (pending === null) return null;
  if (pending === undefined || !pending.length) return ids;
  if (pending.length + ids.length > capacity) return null;
  const joined = new Uint32Array(pending.length + ids.length);
  joined.set(pending);
  joined.set(ids, pending.length);
  return joined;
};

/** Moves the marked ids to every serializer of the world, and returns them. */
export const consumeDeltaDirtyTracking = (world: World): Map<Store, Uint32Array> => {
  const consumed = new Map<Store, Uint32Array>();
  const state = getState(world);
  if (!state) return consumed;

  const consumers = liveConsumers(state);
  const capacity = capacityOf(world);
  state.dirtyProps.forEach((bucket, store) => {
    if (bucket.count === 0) return;
    const ids = drainBucket(bucket);
    consumed.set(store, ids);
    for (const { dirty } of consumers) dirty.set(store, append(dirty.get(store), ids, capacity));
  });
  if (state.entities.count) {
    const ids = drainBucket(state.entities);
    for (const consumer of consumers) consumer.entities = append(consumer.entities, ids, capacity);
  }
  return consumed;
};

export const clearConsumer = (consumer: DeltaConsumer) => {
  consumer.dirty.clear();
  consumer.entities = NO_IDS;
  consumer.resync = false;
  consumer.resend = false;
};

/** Registers a delta serializer, activating tracking on first use. */
export const addDeltaConsumer = (world: World): DeltaConsumer => {
  activateDeltaDirtyTracking(world);
  const consumer: DeltaConsumer = { dirty: new Map(), entities: NO_IDS, resync: false, resend: false };
  getState(world)!.consumers.push(typeof WeakRef === "undefined" ? { deref: () => consumer } : new WeakRef(consumer));
  return consumer;
};

export const removeDeltaConsumer = (world: World, consumer: DeltaConsumer) => {
  const state = getState(world);
  if (state) state.consumers = state.consumers.filter((ref) => ref.deref() !== consumer);
};

/** Makes every delta serializer compare the whole world next time. */
export const resyncDeltaConsumers = (world: World) => {
  const state = getState(world);
  if (state) for (const consumer of liveConsumers(state)) consumer.resync = true;
};

/** Makes every delta serializer send its pending ids without comparing them. */
export const resendDeltaConsumers = (world: World) => {
  const state = getState(world);
  if (state) for (const consumer of liveConsumers(state)) consumer.resend = true;
};
