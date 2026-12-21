## 工作区与运行中心

- 平铺时收起重复的面板页签，放大和堆叠时保留切换入口。Shell 标题显示当前目录或命令，Agent 等待确认或出错时，标题顶部显示彩色细线。
- 按 `Alt+R` 打开运行中心，按 `b` 将日志停靠到底部。点击上方终端即可继续工作，收起日志后任务继续运行。
- 文件树中按 `.` 切换点文件，`Ctrl+F` 搜索工程文件，`/` 筛选已展开的行。
- 关闭模型时，`Alt+Space` 打开命令搜索。启用模型后仍可使用自然语言指令栏。

[工作区截图](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.4/docs/media/workspace.png) · [停靠运行中心](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.4/docs/media/run.png) · [命令搜索](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.4/docs/media/commands.png)

## 远程终端（实验性）

按 `Alt+O` 选择 SSH 主机或输入 `user@host:端口/会话名`，按 Tab 查看后台会话。再按 `Alt+O` 返回本地。断线后保留最后画面并暂停输入，自动重连时校验会话身份。

两端均需安装本版本，远端入口为 `~/.local/bin/nlsh-gui`。请先在系统 SSH 中核对主机指纹并配置免交互登录。当前每个远程会话支持一个 Shell。远程多面板、文件树、Git、运行中心和模型调度尚未接入。[远程操作手册](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.4/docs/usage.md#远程终端实验性)

## 安装和更新

适用于 Ubuntu 24.04 和 Fedora 43 的 x86_64 桌面。已安装 v0.1.1 或更新版本的用户可执行 `nlsh-gui-update`。已有会话继续运行原版本，使用 `nlsh-gui --session preview-014` 可在新会话体验新版。

首次安装请下载本页的 `install.sh`，检查后执行 `bash install.sh`。可选的本地模型仍为 v25，使用 `--with-model` 一并安装。[安装说明](https://github.com/DDGRCF/nlsh-gui#安装)
