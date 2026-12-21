## 悬浮面板与新建菜单

- 按 `Alt+F` 将当前终端悬浮在工作区上方，相邻分屏自动填满空位。再次按下可放回原位。堆叠里只提起当前页。
- 拖动标题栏移动面板，拖边框或四角调整大小。拖到工作区边缘可预览放回位置。按 `Esc` 取消拖动，按 `Alt+U` 撤销布局改动。
- 按 `Alt+V` 暂时收起或显示整个悬浮层。工程会记住浮窗的位置和大小。全部面板都已悬浮时，先放回一个再收起其余面板。
- 按 `Alt+A` 新建 Shell 或 Agent。用 `h/l` 在「自动」「堆叠」「悬浮」之间切换，默认选择「自动」。`Alt+T` 直达堆叠。
- 指令栏支持“把 Codex 悬浮起来放到右下角”和“取消悬浮”。Agent 接口新增 `float` 和 `tile`，支持预演。

[操作演示](https://raw.githubusercontent.com/DDGRCF/nlsh-gui/v0.1.3/docs/media/floating.mp4) · [新建菜单截图](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.3/docs/media/launcher.png) · [操作手册](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.3/docs/usage.md#悬浮面板)

## 安装和更新

适用于 Ubuntu 24.04 和 Fedora 43 的 x86_64 桌面。已安装 v0.1.1 或更新版本的用户可执行 `nlsh-gui-update`。已有会话继续运行原版本，使用 `nlsh-gui --session preview-013` 可在新会话体验新版。

首次安装请下载本页的 `install.sh`，检查后执行 `bash install.sh`。可选的本地模型仍为 v25，使用 `--with-model` 一并安装。[安装说明](https://github.com/DDGRCF/nlsh-gui#安装)
