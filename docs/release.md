# Linux 版本维护

## 用户更新

安装 v0.1.1 或更新版本后执行 `nlsh-gui-update`，在源码目录也可以执行 `make update`。安装器先获取 SHA256SUMS，当前包的摘要一致就跳过程序下载。已有默认模型的安装会同步校验目标版本的权重。首次安装用 `--with-model`，仅添加模型用 `--model-only`。

```bash
nlsh-gui-update
nlsh-gui-update --rollback
NLSH_VERSION=v0.1.1 nlsh-gui-update
```

安装目录默认在 `~/.local/opt/nlsh-gui/`，每个版本按版本号和摘要单独存放。current 和 previous 指向当前和前一个版本。回滚使用本地文件，不下载程序。模型按文件名共享，更新不会清除旧权重和用户配置。使用 `nlsh-gui --session preview` 打开新的宿主查看更新。不要为升级强制结束用户会话。

## 维护者发布

在 Linux x86_64 上准备 Rust、GNU Make、CMake、Clang、GNU tar、binutils、Git、Docker 和已登录的 GitHub CLI。发布包需要在目标系统支持的 glibc 上构建，最终以双系统容器验收为准。

1. 修改 [更新说明](release-notes.md)，审查差异，提交到本地 main。工作区需要干净。发布前以独立窗口验证输入法、窗口缩放、文件树与后台接回。
2. 执行 `make release`。命令会获取远端 main 和标签，检查是否可快进。尚未发布的版本沿用 Cargo.toml 的 workspace.package.version。当前版本已发布时，有新提交则生成补丁版本提交，没有改动则退出。跨大版本或次版本时自行更新 Cargo.toml 和 Cargo.lock。
3. 脚本执行 `make check`，从该提交按清单组装发行包，再验证安装、重复更新、损坏包拦截、回滚和双系统运行。通过后推送 main，上传草稿附件并发布 GitHub Release。失败时检查本地版本提交、远端标签和草稿，避免重复生成版本。不要覆盖已发布的附件。

程序发布只包含 Linux 压缩包、安装脚本和 SHA256SUMS。校验文件用于检查传输完整性。训练记录、个人配置和 GGUF 都不会进入程序归档。

## 本地验收

```bash
make package       # 只构建、检查、打包
make verify        # 另测安装脚本和双发行版容器
make desktop-test  # 图形桌面，需 Python msgpack 和 Neovim
```

容器测试在 Ubuntu 24.04 和 Fedora 43 上直接解压发布包，从其他目录运行无模型冒烟测试。默认容器需要能安装依赖。离线环境使用环境变量 `UBUNTU_IMAGE`、`FEDORA_IMAGE` 指向预装 Bash、tar、gzip、libgomp、libstdc++ 和字体的对应镜像。使用 Podman 时设 `CONTAINER_ENGINE=podman`。容器不覆盖桌面 GPU、输入法或桌面通知。

可用 `NLSH_PREFIX` 隔离安装与桌面入口，用 `NLSH_RELEASE_DIR` 指向本地发行目录。下例只写入临时目录。

```bash
sandbox=$(mktemp -d /tmp/nlsh-install.XXXXXXXX)
NLSH_PREFIX="$sandbox" NLSH_RELEASE_DIR="$PWD/dist/v0.1.1" bash scripts/install.sh
"$sandbox/bin/nlsh-gui" --smoke-test --no-model
```

## 模型发布

模型与程序分开发版。新权重使用新的文件名，保留旧版模型供回滚。

1. 审核最终量化文件的来源、授权、隐私和评测结果。同步 `config/native-models.txt`、`config/model.sha256`、`config/model-repo.txt` 和[模型卡](model-card.md)。
2. 使用 `uvx --with socksio --from huggingface_hub hf auth login` 登录 Hugging Face。执行 `scripts/model/publish.sh 用户名/模型仓库`，只上传校验过的 GGUF 与模型卡。
3. 用 `scripts/model/download.sh "$sandbox/models"` 从公开地址下载并核对摘要，使用 `--model` 和 `--smoke-test` 验证。通过后再发布使用该模型的程序版本。
