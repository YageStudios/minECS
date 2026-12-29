import { workerWorld } from "minecs";
import { createHost } from "./host";

workerWorld().then(
  (world) => {
    const host = createHost(world, (message, transfer) => postMessage(message, { transfer }));
    addEventListener("message", ({ data }) => data.type && host.handle(data));
  },
  (error) => postMessage({ type: "error", message: String(error) }),
);
