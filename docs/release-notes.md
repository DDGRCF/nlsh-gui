- 换用新的叠层终端图标，应用菜单、Dock 和窗口使用统一标识。
- 安装后可执行 `nlsh-gui-update` 更新，使用 `nlsh-gui-update --rollback` 离线回滚。更新保留用户设置、模型与后台任务。
- 按功能拆分窗口控制、绘制、面板动作和文件树模块。Pi 扩展入口移至 `integrations/pi/nlsh-pi.mjs`。
- 维护命令统一收录在 `make help`，支持 `make verify` 和 `make release`。

首次安装或从 v0.1.0 升级，下载本页的 `install.sh` 并运行 `bash install.sh`。需要本地 AI 功能时可加 `--with-model`。[安装说明](https://github.com/DDGRCF/nlsh-gui#安装) · [Hugging Face 模型](https://huggingface.co/DDGRCF/nlsh-gui-qwen3-0.6b-gguf)
