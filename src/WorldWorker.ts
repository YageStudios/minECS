import type { Query, World } from "./Types";
import type { SystemImpl } from "./System";
import { SparseSetImpl } from "./SparseSet";
import { $boundQuery } from "./System";
import { peekQuery } from "./Query";
import { $worker } from "./Internal";
import type { ValueReader, ValueWriter } from "./SharedValues";

/** What a page needs of the Worker (or MessagePort) that runs the world's systems. */
export type WorldWorker = { postMessage(message: any): void };

/** What a worker needs to hear from the page: its own global scope, or a MessagePort. */
export type WorldPort = {
  addEventListener(type: "message", listener: (event: any) => void): void;
  removeEventListener(type: "message", listener: (event: any) => void): void;
  start?(): void;
};

/** A query of the page's draw systems. */
export type DrawQuery = { types: string[]; depth: number; hooks: boolean };

/** The memory of a world, sent once from the page to the worker. */
export type WorldMemory = {
  minecs: "world";
  id: number;
  size: number;
  /** With their fields, to notice when both sides do not have the same. */
  components: { type: string; fields: string }[];
  draw: DrawQuery[];
  buffers: SharedArrayBuffer[];
};

/** Hands out the world's buffers. Both sides ask for the same ones in the same order. */
export type Alloc = (bytes: number) => ArrayBuffer;

const FRAME = 0;
const CURSOR = 1;
const SIZE = 2;

const LENGTH = 0;
const VERSION = 1;

/** `adds` counts how often each id joined or left, for systems with hooks. */
type SharedList = { head: Int32Array; dense: Uint32Array; sparse: Uint32Array; adds: Uint32Array | null };

export type WorldLink = {
  /** True on the page, which can read the world but not change it. */
  page: boolean;
  head: Float64Array;
  /** Null once the world is created. */
  alloc: Alloc | null;
  /** Same, for a buffer the worker can grow. */
  allocGrowable(bytes: number, maxBytes: number): any;
  /** Set for the query's entities, or null when the page does not use the query. */
  createSet(key: string): SparseSetImpl | null;
  /** Adds the counters for draw systems with hooks. */
  countJoins(): void;
  /** The memory for the worker, complete once the world is created. */
  memory: WorldMemory;
  /** Entity lists on the page are only updated between draws. */
  draws: number;
  /** The page keeps the lists it has while the worker loads a world. */
  loading: boolean;
  /** Publishes every list. */
  publishLists(): void;
  /** Strings, objects and arrays without a fixed length, for worlds that have them. */
  writer: ValueWriter | null;
  reader: ValueReader | null;
  worker: WorldWorker | null;
  close: (() => void) | null;
};

export const workerLink = (world: World): WorldLink | undefined => (world as any)[$worker];

export const assertNotPage = (world: World) => {
  if (workerLink(world)?.page) readOnly();
};

export const readOnly = (): never => {
  throw new Error("minECS - this world runs in a worker, change or serialize it there");
};

/** In place of the world's delta state on a page, read by everything that adds or removes components. */
export const readOnlyHolder = {
  get state() {
    return readOnly();
  },
};

export const queryKeyOf = (types: string[]) => types.slice().sort().join("|");

let nextWorldId = 1;

/** Shared memory for a new world on the page. */
export const createMemory = (size: number, components: WorldMemory["components"], draw: DrawQuery[]): WorldMemory => {
  if (typeof SharedArrayBuffer === "undefined") {
    throw new Error(
      "minECS - a world with a worker needs SharedArrayBuffer, which browsers only have on pages served with " +
        "Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp",
    );
  }
  return { minecs: "world", id: nextWorldId++, size, components, draw, buffers: [] };
};

const createGrowable = (bytes: number, maxBytes: number): SharedArrayBuffer => {
  if (!("grow" in SharedArrayBuffer.prototype)) {
    throw new Error(
      "minECS - a world with strings or objects needs a browser with growable SharedArrayBuffers for a worker",
    );
  }
  for (;;) {
    try {
      return new (SharedArrayBuffer as any)(bytes, { maxByteLength: maxBytes });
    } catch (error) {
      // Only address space is taken, but there can be too little of it left.
      if (maxBytes <= bytes * 16) throw error;
      maxBytes /= 2;
    }
  }
};

/** Runs a load, after which the page gets the new values first and the lists second. */
export const loadShared = <T>(world: World, all: boolean, load: () => T): T => {
  assertNotPage(world);
  const link = workerLink(world);
  if (!link) return load();
  link.loading = true;
  try {
    return load();
  } finally {
    link.loading = false;
    try {
      link.writer?.loaded(all);
    } finally {
      link.publishLists();
      link.writer?.publishUnset();
    }
  }
};

/** `worker` is null in the worker, where the memory already has its buffers. */
export const createLink = (memory: WorldMemory, worker: WorldWorker | null) => {
  const { buffers, size, draw } = memory;
  const page = worker !== null;
  let next = 0;
  const alloc: Alloc = (bytes) => {
    if (page) buffers.push(new SharedArrayBuffer(bytes));
    const buffer = buffers[next++];
    if (!buffer || buffer.byteLength !== bytes) {
      throw new Error("minECS - the components in the worker have other fields than those on the page");
    }
    // TypeScript does not take shared memory everywhere it takes an ArrayBuffer.
    return buffer as unknown as ArrayBuffer;
  };

  const allocGrowable = (bytes: number, maxBytes: number) => {
    if (page) buffers.push(createGrowable(bytes, maxBytes));
    return buffers[next++];
  };

  const head = new Float64Array(alloc(24));
  if (page) head[SIZE] = size;

  const createIds = () => new Uint32Array(alloc((size + 1) * 4));
  const createList = (): SharedList => ({
    head: new Int32Array(alloc(8)),
    dense: createIds(),
    sparse: createIds(),
    adds: null,
  });

  const link: WorldLink = {
    page,
    head,
    alloc,
    allocGrowable,
    createSet: () => null,
    countJoins: () => {
      for (const { types, hooks } of draw) {
        const [list, pending] = counted.get(queryKeyOf(types))!;
        // Leaving counts as well, since an entity can leave and come back between two draws.
        if (hooks && !list.adds) list.adds = pending.adds = createIds();
      }
    },
    memory,
    draws: 0,
    loading: false,
    publishLists: () => shared.forEach((set) => set.publishAll()),
    writer: null,
    reader: null,
    worker,
    close: null,
  };
  const shared: SharedSet[] = [];
  const createSet = (list: SharedList) => {
    if (page) return new PageSet(list, link);
    const set = new SharedSet(list, link);
    shared.push(set);
    return set;
  };

  const entities = createSet(createList());
  const lists = new Map<string, SharedList[]>();
  const counted = new Map<string, SharedList[]>();
  for (const { types } of draw) {
    const key = queryKeyOf(types);
    if (lists.has(key)) continue;
    const both = [createList(), createList()];
    counted.set(key, both);
    lists.set(key, both.slice());
  }
  // Each query takes its list first and its pending removals second.
  link.createSet = (key) => {
    const list = lists.get(key)?.shift();
    return list ? createSet(list) : null;
  };
  return { link, entities };
};

/** `frame`, `entityCursor` and `size` of a shared world. */
export const headDescriptors = ({ head, page }: WorldLink): PropertyDescriptorMap => {
  const slot = (index: number): PropertyDescriptor => ({
    get: () => head[index],
    set: page ? readOnly : (value: number) => void (head[index] = value),
    enumerable: true,
    configurable: true,
  });
  return { frame: slot(FRAME), entityCursor: slot(CURSOR), size: slot(SIZE) };
};

/** The worker's side of a list the page reads. `dense` stays a plain array and is written to both. */
class SharedSet extends SparseSetImpl {
  private list: SharedList;
  private link: WorldLink;

  constructor(list: SharedList, link: WorldLink) {
    super(0);
    this.sparse = list.sparse;
    this.list = list;
    this.link = link;
  }

  protected grow(): never {
    throw new Error("minECS - entity id outside of the world");
  }

  private publish(length: number) {
    // The length goes last: until then the page sees the old list, at worst with one id twice.
    Atomics.store(this.list.head, LENGTH, length);
    Atomics.add(this.list.head, VERSION, 1);
  }

  publishAll() {
    if (this.link.loading) return;
    const { dense, list } = this;
    for (let i = 0; i < dense.length; i++) list.dense[i] = dense[i];
    this.publish(dense.length);
  }

  reindex() {
    super.reindex();
    this.publishAll();
  }

  add(val: number) {
    if (!super.add(val)) return false;
    const { list } = this;
    const { length } = this.dense;
    if (list.adds) list.adds[val]++;
    if (this.link.loading) return true;
    list.dense[length - 1] = val;
    this.publish(length);
    return true;
  }

  remove(val: number) {
    const { dense } = this;
    const { length } = dense;
    super.remove(val);
    if (dense.length === length || this.link.loading) return;
    const index = this.sparse[val];
    if (index < dense.length) this.list.dense[index] = dense[index];
    this.publish(dense.length);
  }

  sync(ids: number[]) {
    const { adds } = this.list;
    const joined = adds ? ids.filter((id) => !this.has(id)) : [];
    super.sync(ids);
    for (const id of joined) adds![id]++;
    this.publishAll();
  }

  reset(altDense?: number[], altSparse?: ArrayLike<number>) {
    super.reset(altDense, altSparse);
    const { adds } = this.list;
    if (adds) for (const id of this.dense) adds[id]++;
    this.publishAll();
  }
}

/** The page's side: `dense` is a plain copy, made again only when the list changed since the last draw. */
class PageSet extends SparseSetImpl {
  list: SharedList;
  private link: WorldLink;
  private ids: number[];
  private version = 0;
  private draw = -1;

  constructor(list: SharedList, link: WorldLink) {
    super(0);
    this.ids = this.dense;
    this.sparse = list.sparse;
    this.list = list;
    this.link = link;
    Object.defineProperty(this, "dense", { get: () => this.read(), enumerable: true, configurable: true });
  }

  private read(): number[] {
    const { ids, link } = this;
    if (this.draw === link.draws) return ids;
    this.draw = link.draws;
    const { head, dense } = this.list;
    // The worker may be changing the list. After three tries the next draw takes over.
    for (let i = 0; i < 3; i++) {
      const version = Atomics.load(head, VERSION);
      if (version === this.version) break;
      const length = Atomics.load(head, LENGTH);
      if (ids.length > length) ids.length = length;
      for (let at = 0; at < length; at++) ids[at] = dense[at];
      this.version = version;
    }
    return ids;
  }

  has(val: number) {
    const index = this.list.sparse[val];
    return index !== undefined && index < Atomics.load(this.list.head, LENGTH) && this.list.dense[index] === val;
  }

  add(): never {
    return readOnly();
  }

  remove(): never {
    return readOnly();
  }

  sync(): never {
    return readOnly();
  }

  reset(): never {
    return readOnly();
  }
}

/** Queries with pending removals, which the page sees from their lists. */
export class PageDirtyQueries extends Set<Query> {
  has(query: Query) {
    return Atomics.load((query.toRemove as unknown as PageSet).list.head, LENGTH) > 0;
  }
}

const $known = Symbol("known");
type Known = { version: number; ids: number[]; adds: Uint32Array };

/** Runs the hooks of a draw system on the page for the entities that joined or left since the last draw. */
export const runPageHooks = (world: World, system: SystemImpl<any>) => {
  const query = system[$boundQuery];
  if (!query || (!system.init && !system.cleanup)) return;
  const { adds, head } = (query as unknown as PageSet).list;
  if (!adds) return;
  const pending = (query.toRemove as unknown as PageSet).list.head;
  const version = Atomics.load(head, VERSION) + Atomics.load(pending, VERSION);
  const known: Known = ((system as any)[$known] ??= { version: 0, ids: [], adds: new Uint32Array(adds.length) });
  if (known.version === version) return;
  const ids = peekQuery(world, query);
  // 0 means that it is not in the query.
  const next = new Uint32Array(adds.length);
  for (let i = 0; i < ids.length; i++) next[ids[i]] = adds[ids[i]] || 1;
  (system as any)[$known] = { version, ids, adds: next };
  for (const id of known.ids) if (known.adds[id] !== next[id]) system.cleanup?.(world, id);
  for (const id of ids) if (known.adds[id] !== next[id]) system.init?.(world, id);
};

/** Resolves with the next world a page sends to this worker. */
export const receiveMemory = (port: WorldPort): Promise<WorldMemory> =>
  new Promise((resolve) => {
    const listener = ({ data }: { data: any }) => {
      if (data?.minecs !== "world" || data.taken) return;
      data.taken = true;
      port.removeEventListener("message", listener);
      resolve(data);
    };
    port.addEventListener("message", listener);
    port.start?.();
  });
