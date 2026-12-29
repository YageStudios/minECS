import { Base64 } from "js-base64";
import {
  addComponent,
  addEntity,
  applyDelta,
  clearWorldTiming,
  createDeltaSerializer,
  createWorld,
  defineQuery,
  deleteWorld,
  deserializeWorld,
  disableComponent,
  entityExists,
  getComponentByType,
  getSystem,
  getSystemsByType,
  type SystemImpl,
  hasComponent,
  isComponentRegistered,
  removeComponent,
  removeEntity,
  SerialMode,
  serializeWorld,
  serializeWorldView,
  snapshot,
  stepWorld,
  stepWorldDraw,
  stepWorldTiming,
  type World,
} from "../../src/index";
import { encode, decode } from "./values";
import { registerMovementComponent } from "./movement";
import { component, registerComponent } from "./schema";
import { describe, registerSystem, type Events, type SystemSpec } from "./systems";
import { observe } from "./observe";
import { hashWorldState } from "./state-hash";

type Payload = { mode: "json" | "jsonText" | "binary" | "base64"; data: any };

function lookup<T>(entries: Map<string, T>, key: string, kind: string) {
  const value = entries.get(key);
  if (value === undefined) throw new Error(`unknown ${kind}`);
  return value;
}

export function runner() {
  const worlds = new Map<string, World>();
  const names = new Map<string, number>();
  const inputs = new Map<string, any>();
  const systems = new Map<string, ReturnType<typeof registerSystem>>();
  const serializers = new Map<string, ReturnType<typeof createDeltaSerializer>>();
  const payloads = new Map<string, Payload>();
  const events: Events = [];
  const id = (ref: number | string) => {
    if (typeof ref === "number") return ref;
    return lookup(names, ref, `entity ${ref}`);
  };
  const save = (name: string, payload: Payload) => {
    payloads.set(name, payload);
    return payload.mode === "json" ? { mode: "json", data: encode(payload.data) } : payload;
  };

  function execute(op: Record<string, any>, capture: { input?: unknown }) {
    const key = op.world ?? "main";
    switch (op.op) {
      case "getInput":
        if (!inputs.has(op.input)) throw new Error("unknown input");
        return encode(inputs.get(op.input));
      case "setInputIndex": {
        const data = lookup(inputs, op.input, "input");
        data[op.field][op.index] = decode(op.value);
        return null;
      }
      case "registerComponent":
        if (op.generated) registerMovementComponent(op.name);
        else registerComponent(op.name, op.fields, op.category);
        return null;
      case "registerSystem":
        systems.set(op.name, registerSystem(op as SystemSpec, events));
        return null;
      case "createWorld":
        worlds.set(
          key,
          createWorld(op.size, {
            components: op.components?.map((n: string) => getComponentByType(n)),
            systems: op.systems?.map((n: string) => systems.get(n)),
          }),
        );
        return null;
      case "resetDelta":
        lookup(serializers, op.serializer, "serializer").reset();
        return null;
      case "generateDelta": {
        const s = lookup(serializers, op.serializer, "serializer");
        const bytes = op.view ? s.serializeView(8) : new Uint8Array(s.serialize());
        return save(op.as, { mode: "binary", data: Base64.fromUint8Array(bytes) });
      }
      case "deserializeWorld": {
        const { mode, data } = op.payload ?? lookup(payloads, op.from, "payload");
        let input = data;
        if (mode === "binary") input = Base64.toUint8Array(data);
        if (mode === "json" && op.payload) input = decode(data);
        if (mode === "jsonText") input = JSON.parse(data);
        worlds.set(key, deserializeWorld(input, worlds.get(key)));
        return null;
      }
    }

    const w = lookup(worlds, key, "world");
    const accessor = () => w(component(op.component), id(op.entity)) as any;
    const query = () => defineQuery(op.components.map(component));
    const instance = () => getSystem(w, lookup(systems, op.name, "system"));
    switch (op.op) {
      case "deleteWorld":
        deleteWorld(w);
        worlds.delete(key);
        break;
      case "addEntity": {
        const eid = addEntity(w);
        if (op.as !== undefined) names.set(op.as, eid);
        return eid;
      }
      case "removeEntity":
        removeEntity(w, id(op.entity));
        break;
      case "entityExists":
        return entityExists(w, id(op.entity));
      case "isComponentRegistered":
        return isComponentRegistered(w, component(op.component));
      case "hasComponent":
        return hasComponent(w, component(op.component), id(op.entity));
      case "addComponent": {
        const schema = component(op.component);
        const eid = id(op.entity);
        const data = decode(op.data);
        if (op.integrity !== undefined && (!data || Object.getPrototypeOf(data) !== Object.prototype)) {
          throw new Error("minECS - property restrictions require a plain object");
        }
        switch (op.integrity) {
          case "frozen":
            Object.freeze(data);
            break;
          case "sealed":
            Object.seal(data);
            break;
          case "nonextensible":
            Object.preventExtensions(data);
            break;
          case undefined:
            break;
          default:
            throw new Error("unknown property integrity");
        }
        try {
          addComponent(w, schema, eid, data, op.reset);
        } finally {
          if (op.captureInput) capture.input = encode(data);
          if (op.retainInput !== undefined) inputs.set(op.retainInput, data);
        }
        break;
      }
      case "removeComponent":
        removeComponent(w, component(op.component), id(op.entity));
        break;
      case "disableComponent":
        disableComponent(w, component(op.component), id(op.entity));
        break;
      case "get":
        return encode(accessor()[op.field]);
      case "getIndex":
        return encode(accessor()[op.field][op.index]);
      case "set":
        accessor()[op.field] = decode(op.value);
        break;
      case "setIndex":
        accessor()[op.field][op.index] = decode(op.value);
        break;
      case "copy":
        accessor()[op.field] = (w(component(op.source.component), id(op.source.entity)) as any)[op.source.field];
        break;
      case "sum": {
        const a = accessor();
        const b = w(component(op.component), id(op.other)) as any;
        a[op.field] += b[op.field];
        break;
      }
      case "query":
        return [...query()(w)];
      case "peek":
        return query().peek(w);
      case "queryHas":
        return query().has(w, id(op.entity));
      case "sortQuery": {
        const members = query()(w);
        members.sort(op.descending ? (a, b) => b - a : (a, b) => a - b);
        return [...members];
      }
      case "getSystem": {
        const system = instance();
        return system ? describe(system) : null;
      }
      case "getSystemsByType": {
        // The public signature is flat, but the runtime returns one array per query.
        const groups = getSystemsByType(w, op.component) as unknown as SystemImpl[][];
        return groups.map((group) => group.map(describe));
      }
      case "systemQuery": {
        const system = instance();
        return [...system.query(w)];
      }
      case "systemHas":
        return instance().query.has(w, id(op.entity));
      case "nullableTypedColumns": {
        const fields: string[] = [];
        for (const component of w.componentMap.keys()) {
          for (const key of Object.keys(component.primativesSchema ?? {})) {
            const types = component.schema?.properties?.[key]?.type;
            if (types === "null" || (Array.isArray(types) && types.includes("null"))) {
              fields.push(component.type + "." + key);
            }
          }
        }
        return fields;
      }
      case "destroySystem":
        instance().destroy();
        break;
      case "runSystem":
        instance().runAll(w);
        break;
      case "setFrame":
        w.frame = decode(op.value);
        break;
      case "stepWorld":
        stepWorld(w);
        break;
      case "stepWorldDraw":
        stepWorldDraw(w);
        break;
      case "stepWorldTiming":
        stepWorldTiming(w);
        break;
      case "clearWorldTiming":
        clearWorldTiming(w);
        break;
      case "snapshot": {
        if (op.component) return encode(snapshot(w, component(op.component), id(op.entity)));
        if (op.entity !== undefined) return encode(snapshot(w, id(op.entity)));
        return encode(snapshot(w));
      }
      case "hashWorldState":
        return hashWorldState(w);
      case "serializeWorld": {
        if (op.mode === "jsonText")
          return save(op.as, { mode: "jsonText", data: JSON.stringify(serializeWorld(SerialMode.JSON, w)) });
        if (op.mode === "json") return save(op.as, { mode: "json", data: serializeWorld(SerialMode.JSON, w) });
        if (op.mode === "base64") return save(op.as, { mode: "base64", data: serializeWorld(SerialMode.BASE64, w) });
        const bytes =
          op.mode === "view" ? serializeWorldView(w, 8) : new Uint8Array(serializeWorld(SerialMode.BINARY, w));
        return save(op.as, { mode: "binary", data: Base64.fromUint8Array(bytes) });
      }
      case "createDeltaSerializer":
        serializers.set(op.as, createDeltaSerializer(w));
        break;
      case "applyDelta":
        applyDelta(Base64.toUint8Array((op.payload ?? lookup(payloads, op.from, "payload")).data), w);
        break;
      default:
        throw new Error(`unknown operation ${op.op}`);
    }
    return null;
  }

  return (op: Record<string, any>) => {
    let outcome: { result: unknown } | { error: string };
    const capture = {};
    try {
      outcome = { result: execute(op, capture) };
    } catch (err: any) {
      outcome = { error: err?.error?.message ?? err?.message ?? String(err) };
    }
    return {
      ...outcome,
      ...capture,
      events: events.splice(0),
      worlds: Object.fromEntries([...worlds].map(([key, world]) => [key, observe(world)])),
    };
  };
}
