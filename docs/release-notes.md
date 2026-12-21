## 运行中心只支持 VS Code Task

- `Alt+R` 只读取 `.vscode/tasks.json`。移除 Launch、组合启动、E 编辑入口和 Neovim 集成。已有的 `launch.json` 文件会保留。如果之前从 Launch 启动程序，请在 tasks.json 中添加 shell 或 process 任务。
- 保留 `dependsOn` 串并行依赖、变量展开、内置终端、退出码和日志交接。[任务配置示例](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.6/docs/usage.md#任务依赖)

## 目录和剪贴板

- `Alt+E` 临时展开目录时，工作区同步调整宽度。退出后恢复原来的侧栏状态。折叠时 Agent 图标下方不再重复显示名称。
- 在终端面板拖选文字后，可在另一个面板按鼠标中键粘贴。选区使用 PRIMARY，`Ctrl+Shift+C/V` 使用独立的系统剪贴板。
- Wayland 优先使用 wl-clipboard，X11 依次尝试 xclip 和 xsel。中键粘贴需要桌面支持 PRIMARY。

适用于 Ubuntu 22.04、24.04 和 Fedora 42、43 的 x86_64 桌面。已有用户可执行 `nlsh-gui-update`，再用 `nlsh-gui --session preview-016` 打开新会话。已运行的会话继续使用原版本。
