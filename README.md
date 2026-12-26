<p align="center"><img src="packaging/io.github.DDGRCF.NlshGui.png" width="112" alt="nlsh-gui"></p>

# nlsh-gui

**在一个 Linux 终端窗口里，让编程 Agent 写代码，自己看改动、跑测试、跟日志。**

nlsh-gui 是为同时使用多个命令行工具的开发者设计的多面板终端。你可以把 Claude Code、Codex、Pi 和普通 Shell 放进同一个工程。切换工程时，原来的任务继续运行。关掉窗口再回来，也能接着看刚才的输出。

[下载安装](#安装) · [操作演示](#操作演示) · [快捷键](#第一次使用) · [操作手册](docs/usage.md) · [Agent API](docs/agent-api.md) · [开发指南](AGENTS.md) · [发布流程](docs/release.md)

![nlsh-gui 三面板工作区，左侧是文件树和源码，右侧是 Git 差异和单元测试结果](docs/media/workspace.png)

## 操作演示

下面的截图和视频来自 Linux 桌面上的真实窗口。示例工程 Orbit 有一个布局问题，终端行数为奇数时，最下面会少一行。我们用三个面板同时查看分屏代码、修复前后的差异和测试结果。

| 视频 | 操作 |
| --- | --- |
| [▶ 从一个终端拆出三个面板](https://raw.githubusercontent.com/DDGRCF/nlsh-gui/main/docs/media/layout.mp4) | 左边保留源码，右边上下分屏。放大测试输出，恢复布局，再交换两个面板并撤销。 |
| [▶ 把测试终端悬浮起来](docs/media/floating.mp4) | 拖动标题栏、缩放浮窗、收起查看底下的内容，再放回原位。 |
| [▶ 检查改动并运行测试](https://raw.githubusercontent.com/DDGRCF/nlsh-gui/main/docs/media/workflow.mp4) | 在 Git 面板选中改动的文件，查看差异，再从运行中心执行测试。日志显示在弹窗内，收起后保留原布局。 |

<details>
<summary>查看停靠运行中心和命令搜索截图</summary>

![运行中心停靠在底部，仍可操作上方三个终端](docs/media/run.png)

![未启用模型时，按 Alt+Space 查找命令与快捷键](docs/media/commands.png)

</details>

### 和 Agent 一起工作

| 选择 Agent 和创建方式 | 查看 Git 改动 |
| --- | --- |
| [![新建面板时选择 Agent 和创建方式](docs/media/launcher.png)](docs/media/launcher.png) | [![Git 面板按文件展示增删行](docs/media/changes.png)](docs/media/changes.png) |

1. **分配工作。** 用 `Alt+A` 在当前工程打开已安装的 Agent。让它修复问题，自己在旁边的 Shell 里继续工作。用 `Alt+P` 找回面板，或用 `Alt+N` 查看通知。
2. **检查结果。** 用 `Alt+G` 逐个文件查看差异。工程有 `.vscode/tasks.json` 时，按 `Alt+R` 选择并执行任务。内置终端显示输出、退出码和耗时，可按 `b` 停靠到工作区底部，按 `Alt+R` 收起后任务继续运行。支持[串行和并行任务依赖](docs/usage.md#任务依赖)。
3. **把失败日志交给 Agent。** 在运行中心选中任务，按 `A` 选择当前工程里的 Agent。日志路径会填入它的输入框，检查后再发送。

这些操作都可以直接用键盘或鼠标完成。启用[可选的本地模型](#可选的本地模型)后，还可以按 `Alt+Space` 说「打开一个 Pi，然后最大化它」。面板直接使用 Agent 的会话名或终端标题，关闭模型后也能更新。

## 安装

从 v0.1.5 起，发布包支持 **Ubuntu 22.04、24.04 和 Fedora 42、43 的 x86_64 桌面**。使用 Wayland 或 X11，需要可用的 Vulkan 驱动。四个版本使用同一份压缩包。安装脚本需要 Bash、curl、tar、gzip、flock 和 sha256sum。

```bash
# Ubuntu 22.04 / 24.04
sudo apt install git curl libgomp1 libstdc++6 libxkbcommon0 libvulkan1 mesa-vulkan-drivers fonts-noto-cjk

# Fedora 42 / 43
sudo dnf install git curl libgomp libstdc++ libxkbcommon vulkan-loader mesa-vulkan-drivers google-noto-sans-cjk-fonts
```

[终端复制与粘贴](docs/usage.md#终端复制与粘贴)需要剪贴板工具。Wayland 推荐安装 `wl-clipboard`，X11 可安装 `xclip` 或 `xsel`。

下载安装脚本，检查后执行。默认只安装程序，不需要管理员权限。

```bash
curl -fL https://github.com/DDGRCF/nlsh-gui/releases/latest/download/install.sh -o /tmp/nlsh-install.sh
bash /tmp/nlsh-install.sh
export PATH="$HOME/.local/bin:$PATH"
nlsh-gui --no-model
```

在 GNOME 中按 Super，搜索 `nlsh` 或“终端”即可启动，也可以右键固定到收藏夹。首次安装希望启用本地模型时，将上面的安装命令改为 `bash /tmp/nlsh-install.sh --with-model`，直接从应用菜单启动。

程序位于 `~/.local/opt/nlsh-gui/`，入口是 `~/.local/bin/nlsh-gui`。也可以手动下载压缩包和 `SHA256SUMS`，校验、解压后执行 `./nlsh-gui/bin/nlsh-gui --no-model`，保留同目录下的配置和资源。已打开的会话继续运行原版本。

## 更新与回滚

新版可直接执行 `nlsh-gui update`。如果旧版提示不认识 `update`，先用 `nlsh-gui-update` 升级一次，或重新运行安装脚本。未将 `~/.local/bin` 加入 PATH 时可用 `~/.local/bin/nlsh-gui update`。

```bash
nlsh-gui update                 # 更新程序，已有默认模型时同步检查模型
nlsh-gui update --with-model    # 同时安装当前版本的默认模型
nlsh-gui update --rollback      # 离线切回上一次安装的版本
```

安装和更新会在终端显示当前步骤、下载进度、校验结果和版本变化。更新器先校验下载内容，再切换程序路径。同一份发布包不会重复下载。新开会话使用新版，已运行的会话保持原有进程。想立即试用新版，可执行 `nlsh-gui --session preview`。

## 第一次使用

Shell 面板使用终端图标，标题栏与 Agent 面板对齐。光标默认为竖线，终端应用可以切换为块状或下划线。

1. 按 `Alt+A` 新建面板，回车创建 Shell。直接输入 Agent 名称搜索，用上下键选择，回车沿用当前布局。第三方 Agent 需要单独安装并登录。
2. 用 `Alt+h/j/k/l` 切换焦点，加 Shift 移动面板。用 `Alt+F` [悬浮或放回面板](docs/usage.md#悬浮面板)，`Alt+V` 显隐悬浮层，`Alt+Z` 放大或还原，`Alt+U` 撤销布局改动。
3. 按 `Alt+W` 管理工程，`Alt+P` 搜索会话，`Alt+E` 浏览文件，`Alt+G` 查看改动，`Alt+N` 打开通知。
4. 按 `Alt+R` 打开运行中心，用 `b` 停靠到底部。未启用模型时按 `Alt+Space` 搜索命令。
5. 在 `Alt+W` 工程列表点「＋ SSH 工程」或直接按 `Alt+O` 打开[远程连接](docs/usage.md#远程终端实验性)。输入 `主机/会话名`，可同时连接多台主机和同一主机的多个工程。首次连接自动部署轻量宿主，远端无需预装 nlsh-gui。
6. 用 `Alt+M` 将快捷键交给终端内的程序，再按一次解锁。`F1` 查看帮助，`Ctrl+,` 打开设置。

```bash
nlsh-gui --session work          # 新建或接回指定会话
nlsh-gui --list-sessions         # 查看后台会话
nlsh-gui --session work --detach # 收起窗口，保留任务
nlsh-gui --session work --status # 查看窗口和面板状态
```

关闭窗口默认保留后台进程。`--quit` 会结束指定会话的所有面板。关机后恢复工程会重建 Shell 和目录，不会重放命令。

## 可选的本地模型

Qwen3-0.6B v25（Q4_K_M，约 379 MiB）负责面板操作，不执行模型生成的 Shell 命令。启用后按 `Alt+Space`，例如输入“打开一个 Pi，然后最大化它”。默认优先当前工程和焦点面板。手动标题优先，清空后恢复原生标题。

模型与程序分开分发。[Hugging Face 模型仓库](https://huggingface.co/DDGRCF/nlsh-gui-qwen3-0.6b-gguf) 提供权重和模型卡。已有 GGUF 可在设置中粘贴绝对路径，或用 `nlsh-gui --session ai --model /path/to/model.gguf`。下载脚本校验 SHA-256 后才替换文件。使用 `--no-model` 启动的宿主固定关闭模型，请用新会话测试。

```bash
# 安装后可单独获取，也可以在首次安装时使用 --with-model
nlsh-gui update --model-only
nlsh-gui --session ai
```

本地反馈采集默认关闭。打开后请留意指令、工程名和标题中的隐私信息。详见[本地记录](docs/usage.md#本地面板指令记录)。

## 从源码运行

需要稳定版 Rust、GNU Make、C/C++ 编译器、CMake、Clang、libclang、pkg-config 和 Git。首次构建会编译本地推理后端。运行 `make help` 查看命令。

```bash
git clone https://github.com/DDGRCF/nlsh-gui.git
cd nlsh-gui
make check
make run
```

### 目录结构

六个 Rust crate 共享一份 Cargo.lock。窗口、终端和 GPU 在应用层组装。布局、策略、推理和遥测可以分别测试。

```text
nlsh-gui/
├── Makefile                    开发、测试、安装与发布入口
├── Cargo.toml                  工作区成员、版本和共享依赖
├── crates/
│   ├── nlsh-app/
│   │   ├── assets/             字体、图标和第三方许可
│   │   ├── src/
│   │   │   ├── main.rs        命令行入口和启动
│   │   │   ├── session.rs     会话宿主、挂起与接回
│   │   │   ├── remote/        SSH 客户端、无图形宿主与终端快照
│   │   │   ├── render/        GPU、字形缓存、主题
│   │   │   ├── terminal/      PTY、VT 和 Shell 事件
│   │   │   └── ui/
│   │   │       ├── controller/ 事件分发、运行状态与操作执行
│   │   │       ├── cockpit/    窗口绘制、顶栏、指令栏与浮层
│   │   │       ├── panel_plan/ 意图解析、目标绑定、连续操作预演
│   │   │       └── sidebar/    文件树、图标、批量操作和 Git
│   │   └── tests/              会话生命周期集成测试
│   ├── nlsh-core/             协议、共享类型、Agent 注册和配置
│   ├── nlsh-layout/           布局树、预设、历史与工程
│   ├── nlsh-policy/           输入分流、命令校验与启动参数
│   ├── nlsh-brain/            推理服务与本地面板指令模型
│   └── nlsh-telemetry/        进程绑定、工作状态、上下文与额度
├── config/                     策略、模型清单、提示词与输出语法
├── integrations/               Pi 扩展
├── packaging/                  GNOME 桌面入口和应用图标
├── scripts/                    安装更新、发布与 model/ 工具
├── tests/                      桌面交互、安装回滚和发行包测试
└── docs/                       操作手册、Agent API、发布说明与模型卡
```

### 改功能从哪里开始

下表中的相对路径以 `crates/nlsh-app/src/ui/` 为起点。

| 需求 | 入口 | 回归重点 |
| --- | --- | --- |
| 新增按键、鼠标手势 | `controller/events.rs`、`controller/input/`、`controller/shortcuts.rs`、`menu.rs` | 焦点、输入法、快捷键锁与帮助 |
| 修改面板、工程与记忆 | `controller/workspace/`、`reorder.rs`、`motion.rs` | 焦点跟随、撤销重做、后台 PTY 存活 |
| 接入 Agent 或交接 | `controller/agents/`、[Agent API](docs/agent-api.md) | 会话 ID、目标范围、显式确认 |
| 新增自然语言动作 | `panel_plan/`、`controller/commands/` | 同名目标、撤回、失败停止、状态变化 |
| 运行 VS Code 任务 | `controller/runner/` | 任务依赖、变量展开、进程退出和日志 |
| 改变指令栏外观 | `cockpit/dock.rs`、`dock_status.rs` | 单行布局、窄窗口、输入光标 |

### 开发规范

- **模块边界**　输入事件交给控制器，绘制层读取状态生成绘图和命中区域。布局逻辑放到 `nlsh-layout`，平台事件和进程启动留在应用层。
- **操作安全**　默认限定当前工程和焦点面板。同名目标需要消歧。连续操作先预演，失败后停止后续动作。关闭和交接保留确认，禁止执行模型生成的 Shell 命令。
- **交互与性能**　磁盘、Git、推理和进程回收在后台处理。结果返回时校验工程与面板是否仍然有效。修改快捷键时同步提示、手册和测试。
- **构建和数据**　保留单任务构建设置，顺序运行 Cargo。临时日志放 `/tmp`。本地的 `target/`、`dist/`、`models/`、训练样本、令牌及用户会话均不提交。
- **提交前**　运行 `make check`。修改桌面交互时再运行 `make desktop-test`，用独立会话验证窄窗口和关闭模型的情况。详见 [AGENTS.md](AGENTS.md)。

### 一键构建与发布

本机开发可直接执行 `make build`。打包、源码安装和发布还需 Docker 或 Podman，统一在 Ubuntu 22.04 中编译发行包。

| 命令 | 用途 |
| --- | --- |
| `make build` / `make run` | 编译或启动独立开发窗口 |
| `make model` / `make serve` | 下载源码目录使用的模型，或启动可选 GPU 服务 |
| `make package` / `make verify` | 打包到 dist，或进一步验证安装、回滚和 Ubuntu、Fedora 容器 |
| `make install` | 从干净的本地提交构建并安装 |
| `make update` / `make rollback` | 获取 GitHub 最新发行包或回到上一版 |
| `make release` | 维护者从已提交的 main 执行测试、打包、四个系统版本验收、推送和发布 |

发布时若当前版本已经发布且有新提交，脚本会自动递增补丁号，提交 Cargo.toml 与 Cargo.lock。没有新提交时跳过。程序与模型独立发布，详情见[发布流程](docs/release.md)。

## 许可

源码使用 [Apache-2.0](LICENSE)。[Agent 图标](crates/nlsh-app/assets/agent-icons/LICENSE.txt) 和 [文件图标](crates/nlsh-app/assets/file-icons/LICENSE.txt) 各自附有 MIT 许可。
