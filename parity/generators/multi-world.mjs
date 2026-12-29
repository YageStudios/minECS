import { checkedTrace, random } from "./operations.mjs";

// Two lockstep worlds and a third that joins by snapshot and follows a delta stream.
export function multiWorld(seed, steps) {
  const rand = random(seed);
  const pick = (items) => items[rand(items.length)];
  const names = ["10", "2", "91", "Ó", "位置", "🧭", "\ue000"];
  for (let i = 0; i < 93; i++) names.push("Slot" + String(i).padStart(2, "0"));
  for (let i = names.length - 1; i > 0; i--) {
    const j = rand(i + 1);
    [names[i], names[j]] = [names[j], names[i]];
  }
  // The three numeric names precede the ASCII tags. Exercise both sides of 31, 62 and 93.
  const tags = ["10", "2", "91", "Ó", "🧭", "\ue000", "Slot27", "Slot28", "Slot58", "Slot59", "Slot89", "Slot90"];
  const ops = names.map((name) =>
    name === "位置"
      ? { op: "registerComponent", name, fields: { x: "number", y: "float32", name: "string", path: ["int16", 3] } }
      : { op: "registerComponent", name },
  );
  ops.push(
    {
      op: "registerSystem",
      name: "移動",
      components: ["位置"],
      onInit: [{ op: "addComponent", component: "🧭" }],
      onRun: [{ op: "increment", component: "位置", field: "x", value: 0.1 }],
    },
    {
      op: "registerSystem",
      name: "12",
      components: ["位置", "10"],
      depth: 1,
      frameMod: 2,
      frameModOffset: 1,
      onRun: [{ op: "increment", component: "位置", field: "y", value: -0.125 }],
    },
    {
      op: "registerSystem",
      name: "組",
      components: ["位置", "Slot28", "Slot59", "2"],
      depth: 1,
      onRun: [{ op: "addComponent", component: "Slot90" }],
    },
    {
      op: "registerSystem",
      name: "描画",
      components: ["🧭"],
      draw: true,
      onRun: [{ op: "query", components: ["位置", "Slot90"] }],
    },
    {
      op: "registerSystem",
      name: "手動",
      components: ["位置", "Slot27"],
      depth: -1,
      onRun: [{ op: "increment", component: "位置", field: "x", value: 0.0625 }],
    },
    { op: "createWorld", world: "host", size: 100, components: names },
    { op: "createWorld", world: "client", size: 100, components: [...names].reverse() },
  );
  const both = (op) => {
    ops.push({ world: "host", ...op }, { world: "client", ...op });
  };
  const aliases = [];
  const spawn = (entity) => {
    aliases.push(entity);
    both({ op: "addEntity", as: entity });
    both({
      op: "addComponent",
      entity,
      component: "位置",
      data: {
        x: (rand(10_000) - 5000) / 23,
        y: rand(1000) / 7,
        name: `🍎-${seed}-${entity}`,
        path: [rand(65536), -rand(65536), rand(10)],
      },
    });
  };
  const verify = () => {
    ops.push(
      { op: "hashWorldState", world: "host", as: "authoritative" },
      { op: "hashWorldState", world: "client", as: "drawn", sameAs: "authoritative" },
      { op: "hashWorldState", world: "replica", as: "synced", sameAs: "authoritative" },
    );
  };
  spawn("initial");
  for (const component of tags) both({ op: "addComponent", entity: "initial", component });
  both({ op: "query", components: ["91"] });
  both({ op: "query", components: ["2"] });
  both({ op: "stepWorld" });
  ops.push(
    { op: "createDeltaSerializer", world: "host", as: "sync" },
    { op: "generateDelta", world: "host", serializer: "sync", as: "initialState" },
    { op: "deserializeWorld", world: "replica", from: "initialState" },
  );
  verify();
  for (let i = 0; i < steps; i++) {
    const kind = rand(100);
    const component = pick(tags);
    if (!aliases.length || (kind < 24 && aliases.length < 18)) {
      const entity = `p${i}`;
      spawn(entity);
      both({ op: "addComponent", entity, component });
    } else {
      const entity = pick(aliases);
      if (kind < 37) {
        both({ op: "removeEntity", entity });
        aliases.splice(aliases.indexOf(entity), 1);
      } else if (kind < 60) {
        both({ op: pick(["addComponent", "addComponent", "disableComponent", "removeComponent"]), component, entity });
      } else if (kind < 71) {
        const components = [...new Set(["位置", component, pick(tags)])];
        ops.push(
          { op: "query", world: "host", components },
          { op: "query", world: "client", components: [...components].reverse() },
        );
      } else if (kind < 78) {
        ops.push(
          { op: "peek", world: "client", components: [component, "位置"] },
          { op: "stepWorldDraw", world: "client" },
        );
      } else if (kind < 84) {
        both({ op: "runSystem", name: "手動" });
      } else if (kind < 92) {
        both({
          op: "setIndex",
          component: "位置",
          entity,
          field: "path",
          index: rand(3),
          value: rand(100_000) - 50_000,
        });
      } else {
        ops.push({ op: "stepWorld", world: "host" }, { op: "stepWorldTiming", world: "client" });
      }
    }
    if (i % 17 === 16 || i === steps - 1) {
      ops.push(
        { op: "generateDelta", world: "host", serializer: "sync", view: !!rand(2), as: "patch" },
        { op: "applyDelta", world: "replica", from: "patch" },
      );
      if (i % 34 === 33 || i === steps - 1) verify();
    }
  }
  ops.push(
    { op: "serializeWorld", world: "host", as: "final" },
    { op: "serializeWorld", world: "client", as: "independent", sameAs: "final" },
    { op: "serializeWorld", world: "replica", as: "relayed", sameAs: "final" },
  );
  return checkedTrace(ops);
}
