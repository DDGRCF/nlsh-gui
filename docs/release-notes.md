## Linux 兼容性

- 同一份 x86_64 压缩包支持 Ubuntu 22.04、24.04 和 Fedora 42、43。
- 修复 Ubuntu 22.04 启动时找不到 GLIBC_2.38 或 GLIBC_2.39 的问题。无需手动升级系统 glibc。
- 发布前检查二进制依赖，并在四个系统版本上验证安装、终端启动和远程会话列表。

已有用户可执行 `nlsh-gui-update`，用 `nlsh-gui --session preview-015` 打开新会话。正在运行的会话保持原版本。
