import {
  addComponent,
  addEntity,
  defineQuery,
  DrawSystemImpl,
  entityExists,
  removeComponent,
  removeEntity,
  System,
  SystemImpl,
  type World,
} from "../../src/index";
import { component } from "./schema";
import { decode } from "./values";

interface Action {
  op: string;
  ifEntity?: number;
  ifFrame?: number;
  entity?: number;
  component: string;
  components: string[];
  field: string;
  value: unknown;
  data?: unknown;
}

export interface SystemSpec {
  name: string;
  components: string[];
  depth?: number;
  category?: number;
  draw?: boolean;
  frameMod?: number;
  frameModOffset?: number;
  runEmpty?: boolean;
  implementation?: "movement" | "owned" | "hooks";
  onRun?: Action[];
  onInit?: Action[];
  onCleanup?: Action[];
}

export type Events = (number | string | boolean | number[])[][];

export function registerSystem(spec: SystemSpec, events: Events) {
  const { name, components } = spec;
  const Base = spec.draw ? DrawSystemImpl : SystemImpl;
  const act = (w: World, eid: number, actions: Action[] = []) => {
    for (const action of actions) {
      if (action.ifEntity !== undefined && action.ifEntity !== eid) continue;
      if (action.ifFrame !== undefined && action.ifFrame !== w.frame) continue;
      const entity = action.entity ?? eid;
      const target = () => component(action.component);
      switch (action.op) {
        case "spawn":
          addComponent(w, target(), addEntity(w), decode(action.data));
          break;
        case "addComponent":
          addComponent(w, target(), entity, decode(action.data));
          break;
        case "removeComponent":
          removeComponent(w, target(), entity);
          break;
        case "removeEntity":
          removeEntity(w, entity);
          break;
        case "increment":
          (w(target(), entity) as any)[action.field] += action.value;
          break;
        case "query": {
          const q = defineQuery(action.components.map(component));
          events.push([name, "query", [...q(w)]]);
          break;
        }
        case "queryHas": {
          const q = defineQuery(action.components.map(component));
          events.push([name, "queryHas", entity, q.has(w, entity)]);
          break;
        }
        case "throw":
          throw new Error(String(action.value));
        default:
          throw new Error(`unknown system action ${action.op}`);
      }
    }
  };

  const S = {
    [name]: class extends Base {
      static depth = spec.depth ?? 0;
      static frameMod = spec.frameMod ?? 1;
      static frameModOffset = spec.frameModOffset ?? 0;
      static runEmpty = spec.runEmpty ?? false;

      init(w: World, eid: number) {
        events.push([name, "init", eid]);
        act(w, eid, spec.onInit);
      }
      cleanup(w: World, eid: number) {
        events.push([name, "cleanup", eid]);
        if (spec.implementation === "owned") {
          const { owned } = w(component("Owned"), eid) as { owned: number[] };
          for (const child of owned) {
            if (!entityExists(w, child)) continue;
            const relation = w(component("Owner"), child) as { owner: number | null };
            relation.owner = null;
          }
        }
        act(w, eid, spec.onCleanup);
      }
      destroy() {
        events.push([name, "destroy"]);
      }
      runAll(w: World) {
        events.push([name, "runAll"]);
        super.runAll(w);
      }
      run(w: World, eid: number) {
        events.push([name, "run", eid]);
        if (spec.implementation === "movement") {
          const position = w(component("Position"), eid) as { x: number; y: number };
          const velocity = w(component("Velocity"), eid) as { x: number; y: number };
          position.x += velocity.x;
          position.y += velocity.y;
        }
        act(w, eid, spec.onRun);
      }
    },
  }[name];
  // An absent run method leaves pending removals untouched on a manual batch.
  if (spec.implementation === "hooks") Reflect.deleteProperty(S.prototype, "run");
  System(spec.category ?? 0, ...components.map(component))(S);
  return S;
}

export function describe(system: SystemImpl) {
  const { name, category, depth, queryKey } = system.constructor as typeof SystemImpl;
  return { name, category, depth, queryKey };
}
