## Agent 工作状态

- 从 nlsh-gui 启动的 Codex、Claude Code、Pi 和 OpenCode 使用各自的原生事件更新面板和通知。无需开启本地模型。
- 移除终端文字和历史对话的状态推断。没有收到原生事件时显示“状态未知”，不会把长时间无输出当成本轮结束。
- Agent API 的 `activity` 现在用 `running` 表示一般运行中，`tool` 仅表示正在执行工具。

## 使用范围

Codex 需要支持本地 Unix 套接字的 `app-server` 和 `--remote`。Pi 需要支持 `agent_settled` 才能报告最终空闲。普通 Shell 里手动启动的 Agent 和 SSH 远程 Shell 暂不接入工作状态事件。

## 更新

适用于 Ubuntu 22.04、24.04 和 Fedora 42、43 的 x86_64 桌面。执行 `nlsh-gui update`，旧版可使用 `nlsh-gui-update`。已有会话继续使用原进程，可用 `nlsh-gui --session preview` 打开新版。
