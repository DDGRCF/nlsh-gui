# nlsh-gui 开发指南

用中文与用户沟通。先读 [README](README.md) 和相关的[操作手册](docs/usage.md)。本仓库是独立 Cargo 工作区，从含 Cargo.lock 的根目录操作。先查看 `git status --short`，保留用户已有修改。

## 改动入口

| 任务 | 入口 |
| --- | --- |
| 窗口、事件、IME、快捷键、指令状态 | `crates/nlsh-app/src/ui/{controller,cockpit,shortcuts,menu,dock_status}.rs` |
| 文件树、Git、批量操作、VS Code 任务 | 同目录的 `explorer.rs`、`sidebar.rs`、`file_ops.rs`、`git.rs`、`runner.rs` |
| 布局树、焦点、工程、历史 | `crates/nlsh-layout/src/` 和 UI 的 `projects.rs`、`reorder.rs`、`motion.rs` |
| 面板动作、Agent 接入和交接 | [控制协议](AGENT_API.md)、UI 的 `agent.rs`、`panel_plan.rs`、`semantic.rs`、`handoff.rs` |
| 终端、渲染、状态采集 | `crates/nlsh-app/src/{terminal,render}/`、`crates/nlsh-telemetry/` |
| 模型、协议、执行策略 | `nlsh-brain`、`nlsh-core`、`nlsh-policy` 和 `config/` |

## 开发与验证

- 先定位相关文件，避免遍历构建目录、模型和历史数据。临时文件和日志放在 `/tmp`。耗时任务放后台，结束后检查退出状态和日志。
- 保留 `.cargo/config.toml` 的单任务设置。按顺序运行以下命令，同一时间只运行一个 Cargo 构建、测试或 Clippy 进程。
- 改动快捷键时同步菜单、提示、操作手册和测试。验证普通窗口、窄窗口和关闭模型三种状态。渲染预览使用示例数据，交互回归需真实窗口。
- 调试使用独立名称的测试会话。接回已有会话会继续使用旧进程。只对自己新建的测试会话执行 `--quit`，它会结束所有面板。
- 默认在当前工程和焦点面板内操作。连续指令先预演，执行失败停止后续动作。保留关闭、交接确认。模型只管理面板和近期标题，禁止执行模型生成的 Shell 指令。保留手工标题和用户选择。
- 保持 UI 线程响应，磁盘、Git、推理、进程回收放后台，异步结果应用前校验目标。详细通知走上方浮窗，执行状态留在指令栏末尾。

```bash
export CARGO_BUILD_JOBS=1 CMAKE_BUILD_PARALLEL_LEVEL=1 MAKEFLAGS=-j1
nice -n 10 cargo test --locked --release --workspace -- --test-threads=1
nice -n 10 cargo build --locked --release -p nlsh-app
./target/release/nlsh-gui --smoke-test --no-model
git diff --check
```

## 数据与发布

- 配置默认模型见 `config/native-models.txt`。不要静默回退旧版。权重保存在 `models/`，训练在 Colab 进行。生产数据仅用免费服务或本地模型。
- 仅提交公开源码、文档、测试、必要资源与许可。禁止提交令牌、个人路径配置、会话、反馈数据库、训练数据、权重和构建产物。只推送公开分支，禁止镜像推送本地归档。
- 发布按[发布流程](docs/release.md)执行。修改模型时同步文件名、校验值和模型卡。不要在发布操作中自动上传本地训练目录。
