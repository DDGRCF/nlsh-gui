## 新建面板与终端

- 按 `Alt+A` 后可直接输入名称搜索 Shell 和已安装的 Agent，用方向键选择；`Ctrl+Enter` 新建悬浮面板，`Alt+T` 从终端新建堆叠面板。
- Shell 标题栏使用终端图标；光标默认为竖线，终端程序仍可切换块状或下划线光标。
- 在文件树或过滤框中可用 `Alt+1…9` 或 `Alt+h/j/k/l` 切换面板。改善 X11 输入法在切换输入区域时的处理。
- 远程主机列表根据当前会话成功连接的记录排序，失败和自动重连不计入。

## 安装与更新

- 新增 `nlsh-gui update`，支持 `--with-model`、`--model-only` 和 `--rollback`。旧版可继续用 `nlsh-gui-update` 升级。
- 安装和更新显示步骤、下载进度、校验结果和版本变化。已有会话继续运行原版本，新会话使用新版。

适用于 Ubuntu 22.04、24.04 和 Fedora 42、43 的 x86_64 桌面。已有用户可执行 `nlsh-gui-update`，再用 `nlsh-gui --session preview` 打开新会话。
