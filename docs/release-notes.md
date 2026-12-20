首个独立 Linux 版本，支持 Ubuntu 24.04 和 Fedora 43 的 x86_64 桌面。

- 安装后可在 GNOME 应用菜单查找 nlsh-gui，支持固定到 Dock。
- 在同一窗口管理多个工程、Shell 和 Agent，支持布局撤销、堆叠、放大与后台会话。
- 用文件树批量处理文件，查看 Git 改动，运行 VS Code Launch 和 Task 配置。
- 可选本地 Qwen 模型，用自然语言操作面板并生成近期标题。

下载 `install.sh` 后执行 `bash install.sh`，或下载 `nlsh-gui-linux-x86_64.tar.gz` 和 `SHA256SUMS` 手动校验解压。运行 `nlsh-gui --no-model` 可直接使用终端。使用 `bash install.sh --with-model` 可同时下载并校验 [v25 模型](https://huggingface.co/DDGRCF/nlsh-gui-qwen3-0.6b-gguf)。第三方 Agent 需单独安装。

[依赖与安装](https://github.com/DDGRCF/nlsh-gui#安装) · [操作手册](https://github.com/DDGRCF/nlsh-gui/blob/main/docs/usage.md)
