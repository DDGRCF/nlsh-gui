.DEFAULT_GOAL := help
.NOTPARALLEL:
export CARGO_BUILD_JOBS := 1
export CMAKE_BUILD_PARALLEL_LEVEL := 1
CARGO_SERIAL := nice -n 10 env MAKEFLAGS=-j1 cargo
GUI := ./target/release/nlsh-gui
VERSION := $(shell sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/v\1/p' Cargo.toml)

.PHONY: help build test check run desktop-test package verify release install update rollback model serve
help:
	@awk -F ':.*## ' '/^[a-z-]+:.*## / {printf "  %-16s%s\n", $$1, $$2}' Makefile

build: ## 编译 Release 版
	$(CARGO_SERIAL) build --locked --release -p nlsh-app

test: ## 运行工作区测试
	$(CARGO_SERIAL) test --locked --release --workspace -- --test-threads=1

check: test build ## 检查脚本、桌面入口并执行无模型冒烟测试
	@for f in scripts/*.sh scripts/model/*.sh tests/*.sh; do bash -n "$$f" || exit 1; done
	@if command -v desktop-file-validate >/dev/null; then desktop-file-validate packaging/*.desktop; fi
	@if command -v node >/dev/null; then for f in integrations/pi/*.mjs; do node --check "$$f" || exit 1; done; fi
	@if command -v node >/dev/null; then node tests/test-native-activity.mjs; fi
	python3 -B tests/test-headless.py
	NLSH_TEST_BIN=target/release/nlsh-host python3 -B tests/test-headless.py
	python3 -B tests/test-bootstrap.py
	python3 -B tests/test-remote-workspace.py
	$(GUI) --no-model --smoke-test
	git diff --check HEAD

run: build ## 启动独立开发窗口，关闭后结束
	$(GUI) --no-persist

desktop-test: build ## 验证 Agent 接口，需要图形桌面
	python3 -B tests/test-agent.py
	python3 -B tests/test-native-titles.py

package: ## 构建并打包到 dist，不上传
	./scripts/release.sh package

verify: package ## 验证安装、更新、回滚和四个系统版本的兼容性
	./tests/test-install.sh dist/$(VERSION)
	./tests/test-release.sh dist/$(VERSION)

release: ## 一键发布当前 main，自动递增已用版本的补丁号
	./scripts/release.sh publish

install: package ## 安装本地源码构建的程序
	NLSH_RELEASE_DIR="$(CURDIR)/dist/$(VERSION)" ./scripts/install.sh

update: ## 从 GitHub 更新已安装版本
	./scripts/install.sh

rollback: ## 离线切回上次安装的版本
	./scripts/install.sh --rollback

model: ## 下载并校验源码工作区使用的模型
	./scripts/model/download.sh

serve: ## 启动可选的本机 GPU 推理服务
	./scripts/model/serve.sh
