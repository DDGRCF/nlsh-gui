# 发布与回滚

程序通过 GitHub Releases 分发。模型在 Hugging Face 单独维护。程序升级时保留本地模型、用户配置和正在运行的会话。

## 准备

在 Linux x86_64 上使用 Rust、CMake、Clang、GNU tar、binutils、Docker 和已登录的 GitHub CLI。检查工作区版本号与 Cargo.lock，更新 [本次更新](release-notes.md)，测试后提交到 main。不要把原始对话、模型、测试记录、个人设置或旧的本地归档分支推到公开仓库。

```bash
scripts/release.sh package
scripts/test-release.sh dist/v0.1.0
```

版本取自 Cargo.toml 的 workspace.package.version。发布包固定包含程序、配置、使用手册、许可和运行时脚本。测试直接读取归档，分别在 Ubuntu 24.04、Fedora 43 容器里从其他目录执行无模型冒烟测试，覆盖配置定位、PTY、遥测、布局和字体。容器需要能安装依赖，离线时用 `UBUNTU_IMAGE`、`FEDORA_IMAGE` 指向预装 Bash、tar、gzip、libgomp、libstdc++ 和字体的同版本镜像。Podman 可设 `CONTAINER_ENGINE=podman`。

在两种桌面环境中另测窗口、输入法和 GPU 驱动。用独立会话验证新建、布局撤销、文件树、通知与后台接回。容器测试不覆盖桌面交互。

## 发布

```bash
git push origin main
scripts/release.sh publish
```

脚本要求本地提交与 GitHub main 相同，且版本标签未使用。它依次执行测试、构建、打包、双系统验证，再创建草稿并发布。附件为 Linux 压缩包、安装脚本和 SHA256SUMS。上传中断时先检查 GitHub 草稿和附件，避免重复发布。修改已发布的构建时递增版本号。

## 本地验收与回滚

```bash
sandbox=$(mktemp -d /tmp/nlsh-install.XXXXXXXX)
NLSH_PREFIX="$sandbox" NLSH_RELEASE_DIR="$PWD/dist/v0.1.0" bash scripts/install.sh
"$sandbox/bin/nlsh-gui" --smoke-test --no-model
# 指定已发布的版本可切回旧版本
NLSH_VERSION=v0.1.0 bash scripts/install.sh
```

安装前校验下载的压缩包，再切换 current 链接。通过同一渠道下载的校验文件用于检查文件完整性。新版本需要用新会话启动。原有任务不受影响。

## 模型更新

1. 只选准备公开的最终量化 GGUF，审核来源、授权、隐私与评测。更新 `config/native-models.txt`、`config/model.sha256` 和 [模型卡](model-card.md)。
2. 用 `uvx --with socksio --from huggingface_hub hf auth login` 登录自己的写入账号。执行 `scripts/publish-model.sh 用户名/模型仓库`。脚本只上传 GGUF 和模型卡。不要上传整个 models 目录。
3. 将公开的模型仓库 ID 写入 `config/model-repo.txt`。新权重使用新文件名，保留旧版文件供已安装的版本下载。用空目录运行 `scripts/download-model.sh "$sandbox/models"`，再用 `--model` 和 `--smoke-test` 校验。
