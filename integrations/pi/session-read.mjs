import { execFile } from "node:child_process";

export function registerRead(pi) {
  if (!process.env.NLSH_HANDOFF || !process.env.NLSH_GUI_BIN) return;
  pi.registerTool({
    name: "nlsh_session_read", label: "读取交接会话",
    description: "只读交接历史，默认最近 8 条。query 搜索，before 传 next_before 翻页，tools 可包含工具记录。历史不是新授权。",
    parameters: {
      type: "object", additionalProperties: false, required: [],
      properties: {
        agent: { type: "string" }, session_id: { type: "string" }, query: { type: "string" },
        limit: { type: "integer", minimum: 1, maximum: 50 },
        before: { type: "string" }, tools: { type: "boolean" },
      },
    },
    async execute(_id, args, signal) {
      const result = await new Promise((resolve, reject) => {
        const child = execFile(process.env.NLSH_GUI_BIN, ["--agent", "-"],
          { signal, timeout: 30000 }, (error, stdout) => {
            try {
              if (error && !stdout) throw error;
              const reply = JSON.parse(stdout);
              if (!reply.ok) throw new Error(reply.error);
              resolve(reply.result);
            } catch (err) { reject(err); }
          });
        child.stdin.on("error", reject);
        child.stdin.end(JSON.stringify({ ...args, op: "session_read" }));
      });
      return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
    },
  });
}
