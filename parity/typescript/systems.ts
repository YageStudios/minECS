import {
  addComponent,
  addEntity,
  defineQuery,
  DrawSystemImpl,
  entityExists,
  getComponentByType,
  removeComponent,
  removeEntity,
  System,
  SystemImpl,
  type World,
} from "../../src/index";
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
  implementation?: "movement" | "owned";
  onRun?: Action[];
  onInit?: Action[];
  onCleanup?: Action[];
}

export type Events = (number | string | number[])[][];

export function registerSystem(spec: SystemSpec, events: Events) {
  const { name, components } = spec;
  const Base = spec.draw ? DrawSystemImpl : SystemImpl;
  const act = (w: World, eid: number, actions: Action[] = []) => {
    for (const action of actions) {
      if (action.ifEntity !== undefined && action.ifEntity !== eid) continue;
      if (action.ifFrame !== undefined && action.ifFrame !== w.frame) continue;
      const entity = action.entity ?? eid;
      const C = getComponentByType(action.component)!;
      switch (action.op) {
        case "spawn":
          addComponent(w, C, addEntity(w), decode(action.data));
          break;
        case "addComponent":
          addComponent(w, C, entity, decode(action.data));
          break;
        case "removeComponent":
          removeComponent(w, C, entity);
          break;
        case "removeEntity":
          removeEntity(w, entity);
          break;
        case "increment":
          (w(C, entity) as any)[action.field] += action.value;
          break;
        case "query": {
          const q = defineQuery(action.components.map((n) => getComponentByType(n)!));
          events.push([name, "query", [...q(w)]]);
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
          const { owned } = w(getComponentByType("Owned")!, eid) as { owned: number[] };
          for (const child of owned) {
            if (!entityExists(w, child)) continue;
            const relation = w(getComponentByType("Owner")!, child) as { owner: number | null };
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
          const position = w(getComponentByType("Position")!, eid) as { x: number; y: number };
          const velocity = w(getComponentByType("Velocity")!, eid) as { x: number; y: number };
          position.x += velocity.x;
          position.y += velocity.y;
        }
        act(w, eid, spec.onRun);
      }
    },
  }[name];
  System(spec.category ?? 0, ...components.map((n) => getComponentByType(n)!))(S);
  return S;
}

export function describe(system: SystemImpl) {
  const { name, category, depth, queryKey } = system.constructor as typeof SystemImpl;
  return { name, category, depth, queryKey };
}
