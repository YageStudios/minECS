import { resolve } from "path";
import { defineConfig } from "vite";

// Workers share memory with the page, which browsers only allow with these headers.
const headers = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
};

/** Passes WebRTC offers and answers between the two pages of a room. Nothing else goes through it. */
const signalling = () => {
  const rooms = new Map();
  const send = (response, message) => response.write(`data: ${JSON.stringify(message)}\n\n`);

  const listen = (room, request, response) => {
    const members = rooms.get(room) ?? [null, null];
    rooms.set(room, members);
    const player = members.indexOf(null);
    response.writeHead(200, { ...headers, "Content-Type": "text/event-stream", "Cache-Control": "no-store" });
    if (player < 0) return response.end(`data: ${JSON.stringify({ type: "full" })}\n\n`);
    members[player] = response;
    const other = members[1 - player];
    send(response, { type: "welcome", player, alone: !other });
    if (other) {
      send(other, { type: "joined" });
      send(response, { type: "joined" });
    }
    request.on("close", () => {
      members[player] = null;
      if (members[1 - player]) send(members[1 - player], { type: "left" });
      else if (rooms.get(room) === members) rooms.delete(room);
    });
  };

  const handle = (request, response, next) => {
    const url = new URL(request.url, "http://localhost");
    if (url.pathname !== "/signal") return next();
    const room = url.searchParams.get("room") ?? "local";
    if (request.method === "GET") return listen(room, request, response);
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      const other = rooms.get(room)?.[1 - Number(url.searchParams.get("from"))];
      if (other) other.write(`data: ${body}\n\n`);
      response.writeHead(204, headers).end();
    });
  };

  return {
    name: "signalling",
    configureServer: (server) => void server.middlewares.use(handle),
    configurePreviewServer: (server) => void server.middlewares.use(handle),
  };
};

export default defineConfig({
  root: __dirname,
  plugins: [signalling()],
  resolve: { alias: { minecs: resolve(__dirname, "../src/index.ts") } },
  server: { port: 5847, strictPort: true, headers },
  preview: { port: 5847, strictPort: true, headers },
  worker: { format: "es" },
  build: {
    outDir: resolve(__dirname, "../dist-examples"),
    rollupOptions: { input: [resolve(__dirname, "index.html"), resolve(__dirname, "two.html")] },
  },
});
