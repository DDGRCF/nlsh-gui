import { createConnection } from "node:net";

// Reconnect with only the current state. Never replay a completed turn.
export function activityChannel(path) {
  let stream, timer, state, stopped = false, delay = 150;
  function connect() {
    if (stopped || stream || timer || !state) return;
    const link = stream = createConnection(path);
    link.unref();
    link.on("connect", () => { delay = 150; });
    link.on("error", () => link.destroy());
    link.on("close", () => {
      if (link !== stream || stopped) return;
      stream = undefined;
      timer = setTimeout(() => { timer = undefined; connect(); }, delay);
      timer.unref();
      delay = Math.min(4000, delay * 2);
    });
    link.write(state);
  }
  return {
    send(next) {
      if (stopped || next === state) return;
      state = next;
      if (!stream) connect();
      else if (!stream.destroyed) stream.write(state);
    },
    close() {
      stopped = true;
      clearTimeout(timer);
      stream?.end();
    },
  };
}
