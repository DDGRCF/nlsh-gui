## 修复从桌面启动后找不到 Agent 的问题

- 新建、分叉和交接面板时，优先按宿主的 `PATH` 查找 Agent，再检查 `~/.local/bin`、`~/.opencode/bin`、npm、Volta、pnpm、Bun、Cargo 和 nvm 等常用安装位置。
- 通过 nvm 找到 Agent 时，面板和 Codex 后台服务都优先使用同目录的 Node.js。支持数字默认版本，例如 `22` 或 `v22.10.0`。未设置默认版本时，仅在只安装了一个版本的情况下自动选择。
- 查找失败时显示缺失的程序名和排查建议。如果使用自定义路径或 nvm 版本别名，可从能运行该 Agent 的终端启动新会话。

## 更新

适用于 Ubuntu 22.04、24.04 和 Fedora 42、43 的 x86_64 桌面。执行 `nlsh-gui update`，旧版可使用 `nlsh-gui-update`。已有会话继续使用原进程，可用 `nlsh-gui --session preview` 打开新版。
