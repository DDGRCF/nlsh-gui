// Replay only lifecycle events. Exercise the actual extension code and socket.
import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import { activityChannel } from "../integrations/activity.mjs";
import { NlshActivity } from "../integrations/opencode.mjs";

const dir = mkdtempSync("/tmp/nlsh-activity-test-");
process.env.NLSH_ACTIVITY = dir + "/events";
delete process.env.NLSH_HANDOFF;
const server = createServer();
server.listen(process.env.NLSH_ACTIVITY);
await once(server, "listening");
const peers = [];
async function receive(start, expected) {
  const connected = once(server, "connection", { signal: AbortSignal.timeout(2000) });
  await start();
  const [socket] = await connected;
  peers.push(socket);
  let data = "";
  socket.on("data", chunk => { data += chunk; });
  for (let i = 0; i < 100 && data.length < expected.length; ++i) await sleep(10);
  assert.equal(data, expected);
}
try {
  const channel = activityChannel(process.env.NLSH_ACTIVITY);
  await receive(() => channel.send("r"), "r");
  await receive(async () => {
    peers.at(-1).destroy();
    await sleep(50);
    channel.send("c");
    channel.send("i");
  }, "i");
  channel.close();
  await receive(async () => {
    const plugin = await NlshActivity();
    const emit = (type, props) => plugin.event({ event: { type, properties: { sessionID: "a", ...props } } });
    await emit("session.created", {info: {id: "a"}});
    await emit("session.status", {status: {type: "busy"}});
    await emit("session.created", {info: {id: "b", parentID: "a"}});
    await emit("session.idle", {sessionID: "b"});
    await emit("permission.asked", {id: "p"});
    await emit("question.asked", {id: "q"});
    await emit("permission.replied", {requestID: "p"});
    await emit("question.replied", {requestID: "q"});
    await emit("session.error");
    await emit("session.idle");
    await plugin["chat.message"]({sessionID: "new"});
    await emit("session.idle");
    await emit("session.status", {sessionID: "new", status: {type: "busy"}});
    await emit("session.deleted", {info: {id: "new"}});
    await emit("server.instance.disposed");
  }, "?ircqre?r?");
  await receive(async () => {
    const source = ["../activity", "session-read", "pi-session"].map(name =>
      readFileSync(new URL("../integrations/pi/" + name + ".mjs", import.meta.url), "utf8")).join("\n");
    const bind = (await import("data:text/javascript;base64," + Buffer.from(source).toString("base64"))).default;
    const handlers = new Map();
    bind({ on(name, callback) { handlers.set(name, [...handlers.get(name) ?? [], callback]); } });
    const emit = (name, data = {}) => handlers.get(name).forEach(f => f(data, { isIdle: () => true, sessionManager: { getSessionFile: () => undefined } }));
    emit("session_start");
    emit("agent_start");
    emit("message_update", {assistantMessageEvent: {type: "thinking_start"}});
    emit("tool_execution_start", {toolCallId: "a"});
    emit("tool_execution_start", {toolCallId: "b"});
    emit("tool_execution_end", {toolCallId: "b"});
    emit("ui_prompt_start", {kind: "confirm"});
    emit("ui_prompt_end");
    emit("tool_execution_end", {toolCallId: "a"});
    emit("agent_end");
    emit("agent_start");
    emit("agent_settled");
    emit("agent_start");
    emit("message_end", {message: {role: "assistant", stopReason: "error"}});
    emit("agent_settled");
    emit("session_start");
    emit("session_shutdown");
  }, "irhtctrire?i");
} finally {
  for (const peer of peers) peer.destroy();
  server.close();
  rmSync(dir, { recursive: true, force: true });
}
