// Keep only the active transcript visible to the pane's /proc binding.
import { openSync, closeSync, fstatSync, statSync } from "node:fs";
export default function bind(pi) {
  registerRead(pi);
  observeActivity(pi);
  let fd;
  const close = () => {
    if (fd !== undefined) closeSync(fd);
    fd = undefined;
  };
  function refresh(_, ctx) {
    const file = ctx.sessionManager.getSessionFile();
    try {
      if (!file) return close();
      if (fd !== undefined && statSync(file).ino === fstatSync(fd).ino) return;
      close();
      fd = openSync(file, "r");
    } catch {
      // Pi creates the file only after the first persisted message.
      close();
    }
  }
  for (const event of ["session_start", "turn_end", "agent_end", "before_agent_start"])
    pi.on(event, refresh);
  pi.on("session_shutdown", close);
}

import { createConnection } from "node:net";
function observeActivity(pi) {
  if (!process.env.NLSH_ACTIVITY) return;
  const stream = createConnection(process.env.NLSH_ACTIVITY);
  stream.on("error", () => stream.destroy());
  stream.unref();
  const tools = new Set();
  let phase = "?", prompt, last, failed = false;
  function publish() {
    const next = prompt ?? (tools.size ? "t" : phase);
    if (next !== last && !stream.destroyed) stream.write(next);
    last = next;
  }
  pi.on("session_start", (_, ctx) => { phase = ctx.isIdle() ? "i" : "r"; publish(); });
  pi.on("agent_start", () => { failed = false; phase = "r"; publish(); });
  pi.on("message_update", ({ assistantMessageEvent: e }) => {
    if (e?.type === "thinking_start") phase = "h";
    if (e?.type === "thinking_end" || e?.type === "text_start") phase = "r";
    publish();
  });
  pi.on("message_end", ({ message }) => {
    if (message.role === "assistant") failed = message.stopReason === "error";
  });
  pi.on("tool_execution_start", e => { tools.add(e.toolCallId); publish(); });
  pi.on("tool_execution_end", e => { tools.delete(e.toolCallId); phase = "r"; publish(); });
  pi.on("ui_prompt_start", e => { prompt = e.kind === "confirm" ? "c" : "q"; publish(); });
  pi.on("ui_prompt_end", () => { prompt = undefined; publish(); });
  pi.on("agent_settled", e => {
    tools.clear(); prompt = undefined;
    phase = e.aborted ? "?" : failed ? "e" : "i"; publish();
  });
  pi.on("session_shutdown", () => { stream.end(); });
}
