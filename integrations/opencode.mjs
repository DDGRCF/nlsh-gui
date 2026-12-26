import { activityChannel } from "./activity.mjs";

export const NlshActivity = async () => {
  if (!process.env.NLSH_ACTIVITY) return {};
  const channel = activityChannel(process.env.NLSH_ACTIVITY);
  let session, phase = "?", failed = false;
  const tools = new Set(), permissions = new Set(), questions = new Set(), children = new Set();
  const publish = () => {
    const state = failed ? "e" : permissions.size ? "c" : questions.size ? "q" : tools.size ? "t" : phase;
    channel.send(state);
  };
  function select(id) {
    if (!id || id === session || children.has(id)) return;
    session = id;
    tools.clear(); permissions.clear(); questions.clear();
    failed = false; phase = "?";
    publish();
  }
  return {
    "chat.message": async ({ sessionID }) => { select(sessionID); },
    event: async ({ event: { type, properties: p } }) => {
      if (type === "server.instance.disposed") { channel.close(); return; }
      if (!p) return;
      if (type === "session.deleted" && (p.info?.id ?? p.sessionID) === session) {
        session = undefined; channel.send("?"); return;
      }
      if (type === "session.created") {
        if (p.info?.parentID) children.add(p.info.id);
        else { select(p.info?.id); phase = "i"; publish(); }
        return;
      }
      const id = p.sessionID ?? p.part?.sessionID;
      if (!session && type === "session.status") select(id);
      if (!session || id !== session) return;
      switch (type) {
        case "session.status":
          if (p.status?.type !== "idle") { failed = false; phase = "r"; break; }
          // fall through
        case "session.idle":
          tools.clear(); permissions.clear(); questions.clear(); phase = "i"; break;
        case "session.error": failed = true; break;
        case "permission.asked": permissions.add(p.id); break;
        case "permission.replied": permissions.delete(p.requestID); break;
        case "question.asked": questions.add(p.id); break;
        case "question.replied": case "question.rejected": questions.delete(p.requestID); break;
        case "message.part.updated":
          if (p.part.type !== "tool") return;
          if (p.part.state?.status === "running") tools.add(p.part.callID);
          else tools.delete(p.part.callID);
          break;
        default: return;
      }
      publish();
    },
  };
};
