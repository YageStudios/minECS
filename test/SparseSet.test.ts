import { describe, expect, test } from "vitest";
import { SparseSet } from "../src/SparseSet";

describe("SparseSet", () => {
  test("add returns false for duplicates", () => {
    const set = SparseSet();
    expect(set.add(5)).toBe(true);
    expect(set.add(5)).toBe(false);
  });

  test("remove on missing element is a no-op", () => {
    const set = SparseSet();
    set.add(1);
    set.remove(99);
    expect(set.dense.length).toBe(1);
    expect(set.dense[0]).toBe(1);
  });

  test("sort updates sparse indices", () => {
    const set = SparseSet();
    set.add(5);
    set.add(2);
    set.add(8);
    set.add(1);

    set.dense.sort((a, b) => a - b);

    expect(set.dense.length).toBe(4);
    expect(set.dense[0]).toBe(1);
    expect(set.dense[1]).toBe(2);
    expect(set.dense[2]).toBe(5);
    expect(set.dense[3]).toBe(8);
    expect(set.sparse[1]).toBe(0);
    expect(set.sparse[2]).toBe(1);
    expect(set.sparse[5]).toBe(2);
    expect(set.sparse[8]).toBe(3);
    expect(set.has(1)).toBe(true);
    expect(set.has(5)).toBe(true);
    expect(set.has(3)).toBe(false);
  });

  test("reset with alternate arrays replaces contents", () => {
    const set = SparseSet();
    set.add(10);
    set.add(20);

    const altDense = [3, 7];
    const altSparse: number[] = [];
    altSparse[3] = 0;
    altSparse[7] = 1;

    set.reset(altDense, altSparse);

    expect(set.dense.length).toBe(2);
    expect(set.dense[0]).toBe(3);
    expect(set.dense[1]).toBe(7);
    expect(set.has(3)).toBe(true);
    expect(set.has(7)).toBe(true);
    expect(set.has(10)).toBe(false);
  });

  test("reset without arguments clears the set", () => {
    const set = SparseSet();
    set.add(1);
    set.add(2);
    set.reset();
    expect(set.dense.length).toBe(0);
    expect(set.has(1)).toBe(false);
  });

  test("reset to longer, shorter and its own list", () => {
    const set = SparseSet(4);
    for (const list of [[1, 2, 3], [9, 3, 40, 2, 7], [7, 9], [], [5]]) {
      set.reset(list);
      expect([...set.dense]).toEqual(list);
      expect(set.dense).not.toBe(list);
      list.forEach((id, i) => expect(set.sparse[id]).toBe(i));
      for (let id = 0; id < 50; id++) expect([id, set.has(id)]).toEqual([id, list.includes(id)]);
    }
    set.reset(set.dense);
    expect(set.dense.length).toBe(0);
    expect(set.has(5)).toBe(false);
  });

  test("sync gives the same set as reset", () => {
    const lists = [[1, 2, 3], [1, 2, 3, 9], [3, 2], [], [5, 5], [5], [40, 5, 1]];
    const synced = SparseSet(4);
    const reset = SparseSet(4);
    for (const list of lists) {
      synced.sync(list);
      reset.reset(list);
      expect([...synced.dense]).toEqual(list);
      for (let id = 0; id < 50; id++) expect([id, synced.has(id)]).toEqual([id, reset.has(id)]);
      if (list.length) synced.remove(list[0]);
      if (list.length) reset.remove(list[0]);
      expect([...synced.dense]).toEqual([...reset.dense]);
    }
  });

  test("ids outside the index", () => {
    const set = SparseSet(2);
    set.add(1);
    expect([set.has(9), set.has(-1), set.has(0.5), set.has(undefined as any)]).toEqual([false, false, false, true]);
    expect(set.add(undefined as any)).toBe(false);
    set.remove(9);
    expect([...set.dense]).toEqual([1]);
  });
});
