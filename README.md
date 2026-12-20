<p align="center"><img src="packaging/io.github.DDGRCF.NlshGui.png" width="112" alt="nlsh-gui"></p>

# nlsh-gui

Linux 原生多面板终端。把 Shell、Claude Code、Codex、Pi 等放进同一个工程，切换布局、查看 Git 改动、运行任务，关掉窗口后还能接回正在工作的会话。

[下载程序](https://github.com/DDGRCF/nlsh-gui/releases/latest) · [操作手册](docs/usage.md) · [Agent API](AGENT_API.md) · [开发指南](AGENTS.md) · [发布流程](docs/release.md)

## 安装

首个版本面向 **Ubuntu 24.04 和 Fedora 43 的 x86_64 桌面**。使用 Wayland 或 X11，需要可用的 Vulkan 驱动。两种系统使用同一份压缩包。安装脚本需要 Bash、curl、tar、gzip 和 sha256sum。

```bash
# Ubuntu 24.04
sudo apt install git curl libgomp1 libstdc++6 libxkbcommon0 libvulkan1 mesa-vulkan-drivers fonts-noto-cjk

# Fedora 43
sudo dnf install git curl libgomp libstdc++ libxkbcommon vulkan-loader mesa-vulkan-drivers google-noto-sans-cjk-fonts
```

下载安装脚本，检查后执行。默认只安装程序，不需要管理员权限。

```bash
curl -fL https://github.com/DDGRCF/nlsh-gui/releases/latest/download/install.sh -o /tmp/nlsh-install.sh
bash /tmp/nlsh-install.sh
export PATH="$HOME/.local/bin:$PATH"
nlsh-gui --no-model
```

在 GNOME 中按 Super，搜索 `nlsh` 或“终端”即可启动，也可以右键固定到收藏夹。首次安装希望启用本地模型时，将上面的安装命令改为 `bash /tmp/nlsh-install.sh --with-model`，直接从应用菜单启动。

重新执行脚本可升级。程序位于 `~/.local/opt/nlsh-gui/`，入口是 `~/.local/bin/nlsh-gui`。也可以手动下载压缩包和 `SHA256SUMS`，校验、解压后执行 `./nlsh-gui/bin/nlsh-gui --no-model`，保留同目录下的配置和资源。已打开的会话继续运行原版本。

## 第一次使用

1. 按 `Alt+A` 新建面板，回车创建 Shell。用 `j/k` 选择已安装的 Agent，`h/l` 调整放置位置。第三方 Agent 需要单独安装并登录。
2. 用 `Alt+h/j/k/l` 切换焦点，加 Shift 移动面板。用 `Alt+Z` 放大或还原，`Alt+U` 撤销布局改动。
3. 按 `Alt+W` 管理工程，`Alt+P` 搜索会话，`Alt+E` 浏览文件，`Alt+G` 查看改动，`Alt+N` 打开通知。
4. 用 `Alt+M` 将快捷键交给终端内的程序，再按一次解锁。`F1` 查看帮助，`Ctrl+,` 打开设置。

```bash
nlsh-gui --session work          # 新建或接回指定会话
nlsh-gui --list-sessions         # 查看后台会话
nlsh-gui --session work --detach # 收起窗口，保留任务
nlsh-gui --session work --status # 查看窗口和面板状态
```

关闭窗口默认保留后台进程。`--quit` 会结束指定会话的所有面板。关机后恢复工程会重建 Shell 和目录，不会重放命令。

## 可选的本地模型

Qwen3-0.6B v25（Q4_K_M，约 379 MiB）负责面板操作和最近消息标题，不执行模型生成的 Shell 命令。启用后按 `Alt+Space`，例如输入“打开一个 Pi，然后最大化它”。默认优先当前工程和焦点面板。标题手动改名后停止自动总结。

模型与程序分开分发。[Hugging Face 模型仓库](https://huggingface.co/DDGRCF/nlsh-gui-qwen3-0.6b-gguf) 提供权重和模型卡。已有 GGUF 可在设置中粘贴绝对路径，或用 `nlsh-gui --session ai --model /path/to/model.gguf`。下载脚本校验 SHA-256 后才替换文件。使用 `--no-model` 启动的宿主固定关闭模型，请用新会话测试。

```bash
# 安装后可单独获取，也可以在首次安装时使用 --with-model
bash /tmp/nlsh-install.sh --model-only
nlsh-gui --session ai
```

本地反馈采集默认关闭。打开后请留意指令、工程名和标题中的隐私信息。详见[本地记录](docs/usage.md#本地面板指令记录)。

## 从源码运行

使用稳定版 Rust、C/C++ 编译器、CMake、Clang、libclang、pkg-config 和 Git。仓库自带 Cargo.lock，构建包含本地推理后端。

```bash
git clone https://github.com/DDGRCF/nlsh-gui.git
cd nlsh-gui
export CARGO_BUILD_JOBS=1 CMAKE_BUILD_PARALLEL_LEVEL=1 MAKEFLAGS=-j1
nice -n 10 cargo build --locked --release -p nlsh-app
./target/release/nlsh-gui --smoke-test --no-model
./target/release/nlsh-gui --session dev --no-model
```

源码使用 [Apache-2.0](LICENSE)。[Agent 图标](crates/nlsh-app/assets/agent-icons/LICENSE.txt) 和 [文件图标](crates/nlsh-app/assets/file-icons/LICENSE.txt) 各自附有 MIT 许可。
