// Keep only the active transcript visible to the pane's /proc binding.
import { openSync, closeSync, fstatSync, statSync } from "node:fs";
export default function bind(pi) {
  registerRead(pi);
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
