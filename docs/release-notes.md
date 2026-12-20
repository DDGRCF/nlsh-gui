## 运行任务，保留当前布局

- 按 `Alt+R` 打开运行中心。Launch 和 Task 在弹窗内的终端执行，收起弹窗后任务继续运行，原有分屏保持不变。按 `Tab` 输入，按 `Esc` 回到列表。
- 运行结果显示退出码和耗时。非零退出码标为失败，手动停止单独显示。退出码为 0 时，常见警告标记或日志写入失败会触发警告提示。
- Launch 可通过 `preLaunchTask` 和 `postDebugTask` 调用任务。Task 的 `dependsOn` 只引用其他任务，循环依赖会在执行前显示具体路径。
- `Alt+A` 新建面板时，图标与名称左对齐，额度在右侧。工程、面板切换、通知和设置界面也精简了重复信息。

[运行中心截图](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.2/docs/media/run.png) · [配置示例](https://github.com/DDGRCF/nlsh-gui/blob/v0.1.2/docs/usage.md#任务与启动配置的依赖)

## 安装和更新

适用于 Ubuntu 24.04 和 Fedora 43 的 x86_64 桌面。已有 v0.1.1 的用户执行 `nlsh-gui-update` 即可升级。已打开的会话继续运行原版本，使用 `nlsh-gui --session preview-012` 可在新会话体验新版。

首次安装请下载本页的 `install.sh`，检查后执行 `bash install.sh`。可选的本地模型仍为 v25，使用 `--with-model` 一并安装。[安装说明](https://github.com/DDGRCF/nlsh-gui#安装)
