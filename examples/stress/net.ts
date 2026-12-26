// Two players connected with WebRTC. The server only passes on the offer and the answer.
import type { Command, Config } from "./sim";

export type Message =
  | { type: "hello"; config: Config; tick: number; sizes: number[] }
  | { type: "caughtUp" }
  | { type: "activate"; tick: number }
  | { type: "checksum"; world: number; tick: number; value: number }
  | { type: "ping" | "pong"; at: number };

export type Handlers = {
  /** `alone` when the other player is not there yet. */
  welcome(player: number, alone: boolean): void;
  full(): void;
  open(): void;
  left(): void;
  message(message: Message): void;
  command(tick: number, command: Command): void;
  bulk(chunk: ArrayBuffer): void;
};

const CHUNK = 64 * 1024;
const COMMAND = 12;
const CALL = 20;

const encode = (tick: number, { dx, dy, zoom, call }: Command) => {
  const view = new DataView(new ArrayBuffer(call ? CALL : COMMAND));
  view.setUint32(0, tick);
  view.setInt16(4, dx);
  view.setInt16(6, dy);
  view.setInt8(8, zoom);
  if (call) {
    view.setFloat32(12, call[0]);
    view.setFloat32(16, call[1]);
  }
  return view.buffer;
};

const decode = (data: ArrayBuffer): [number, Command] => {
  const view = new DataView(data);
  const call: Command["call"] = data.byteLength === CALL ? [view.getFloat32(12), view.getFloat32(16)] : null;
  return [view.getUint32(0), { dx: view.getInt16(4), dy: view.getInt16(6), zoom: view.getInt8(8), call }];
};

export const connect = (room: string, handlers: Handlers) => {
  const events = new EventSource(`/signal?room=${encodeURIComponent(room)}`);
  let player = 0;
  let peer: RTCPeerConnection | null = null;
  let commands: RTCDataChannel | null = null;
  let bulk: RTCDataChannel | null = null;
  const net = { commandBytes: 0, isOpen: false, send, sendCommand, sendBulk };

  const signal = (message: object) =>
    fetch(`/signal?room=${encodeURIComponent(room)}&from=${player}`, { method: "POST", body: JSON.stringify(message) });

  const close = () => {
    if (!peer) return;
    peer.close();
    peer = null;
    net.isOpen = false;
    handlers.left();
  };

  const start = async () => {
    close();
    // Both players are on this computer, so no STUN or TURN server is needed.
    const connection = (peer = new RTCPeerConnection());
    commands = connection.createDataChannel("commands", { negotiated: true, id: 0 });
    bulk = connection.createDataChannel("bulk", { negotiated: true, id: 1 });
    commands.binaryType = bulk.binaryType = "arraybuffer";
    bulk.bufferedAmountLowThreshold = CHUNK * 16;
    commands.onmessage = ({ data }) => {
      if (typeof data === "string") return handlers.message(JSON.parse(data));
      net.commandBytes += data.byteLength;
      handlers.command(...decode(data));
    };
    bulk.onmessage = ({ data }) => handlers.bulk(data);
    let waiting = 2;
    commands.onopen = bulk.onopen = () => {
      if (--waiting) return;
      net.isOpen = true;
      handlers.open();
    };
    commands.onclose = () => peer === connection && close();
    connection.onicecandidate = ({ candidate }) => candidate && signal({ type: "candidate", candidate });
    if (player === 0) {
      await connection.setLocalDescription();
      signal({ type: "description", description: connection.localDescription });
    }
  };

  // One at a time, since a candidate can arrive while the description before it is being set.
  let queue: Promise<unknown> = Promise.resolve();
  events.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    queue = queue.then(async () => {
      if (message.type === "welcome") handlers.welcome((player = message.player), message.alone);
      else if (message.type === "full") {
        events.close();
        handlers.full();
      } else if (message.type === "joined") await start();
      else if (message.type === "left") close();
      else if (message.type === "candidate") await peer?.addIceCandidate(message.candidate);
      else if (message.type === "description" && peer) {
        await peer.setRemoteDescription(message.description);
        if (message.description.type !== "offer") return;
        await peer.setLocalDescription();
        signal({ type: "description", description: peer.localDescription });
      }
    });
  };

  function send(message: Message) {
    if (commands?.readyState === "open") commands.send(JSON.stringify(message));
  }

  function sendCommand(tick: number, command: Command) {
    if (commands?.readyState === "open") commands.send(encode(tick, command));
  }

  async function sendBulk(data: ArrayBuffer) {
    const channel = bulk!;
    for (let at = 0; at < data.byteLength; at += CHUNK) {
      if (channel.readyState !== "open") return;
      if (channel.bufferedAmount > CHUNK * 64) {
        await new Promise((resolve) => {
          channel.onbufferedamountlow = channel.onclose = resolve;
        });
      }
      if (channel.readyState !== "open") return;
      channel.send(new Uint8Array(data, at, Math.min(CHUNK, data.byteLength - at)));
    }
  }

  return net;
};

export type Net = ReturnType<typeof connect>;
