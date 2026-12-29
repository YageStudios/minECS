// Runs one world for the page, in a worker or on the page itself.
import { deserializeWorld, SerialMode, serializeWorld, type World } from "minecs";
import { checksum, type Command, type Config, type Context, corrupt, setContext, spawn } from "./sim";

export type ToHost =
  | {
      type: "start";
      config: Config;
      index: number;
      screen: ArrayBufferLike;
      tank: ArrayBufferLike | null;
      spawn: boolean;
    }
  | { type: "commands"; commands: (Command | null)[] }
  | { type: "snapshot" }
  | { type: "load"; payload: ArrayBuffer }
  | { type: "corrupt" };

export type FromHost =
  | { type: "ready"; tick: number }
  | { type: "checksum"; tick: number; value: number }
  | { type: "snapshot"; payload: ArrayBuffer }
  | { type: "error"; message: string };

export const CHECK_EVERY = 30;

export const createHost = (world: World, post: (message: FromHost, transfer?: Transferable[]) => void) => {
  let context: Context;
  return {
    handle(message: ToHost) {
      if (message.type === "start") {
        context = setContext(world, message.config, message.index, message.screen, message.tank);
        context.stepped = () => {
          if (world.frame % CHECK_EVERY === 0) post({ type: "checksum", tick: world.frame, value: checksum(world) });
        };
        if (!message.spawn) return;
        spawn(world, message.config, message.index * 1000);
        post({ type: "ready", tick: world.frame });
      } else if (message.type === "commands") {
        context.commands = message.commands;
      } else if (message.type === "snapshot") {
        const payload = serializeWorld(SerialMode.BINARY, world);
        post({ type: "snapshot", payload }, [payload]);
      } else if (message.type === "load") {
        deserializeWorld(message.payload, world);
        context.screen.progress[0] = world.frame * (context.count + 1);
        post({ type: "ready", tick: world.frame });
      } else if (message.type === "corrupt") {
        corrupt(world);
      }
    },
  };
};
