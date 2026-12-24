# 通过 Agent 操作终端工作区

在 Linux 下从仓库根目录运行。使用发行包时，进入安装目录并将下方的 `gui` 改成 `./bin/nlsh-gui`。先启动新版会话。如果同名会话已在运行，程序会连接现有宿主进程。旧版宿主不会热更新，请另起会话以保留现有终端。

```bash
gui=./target/release/nlsh-gui
"$gui" --session agent-demo
"$gui" --session agent-demo --agent '{"op":"capabilities"}'
NLSH_GUI_SESSION=agent-demo pi -e "$PWD/integrations/pi/nlsh-pi.mjs"
```

Pi 扩展默认提供 nlsh_state、nlsh_capabilities、nlsh_preview。明确需要写入时用以下命令启动 Pi。无需修改全局配置，使用其他构建产物时通过 NLSH_GUI_BIN 指定可执行文件的绝对路径。

```bash
NLSH_GUI_SESSION=agent-demo NLSH_GUI_WRITE=1 pi -e "$PWD/integrations/pi/nlsh-pi.mjs"
```

扩展的只读开关仅控制注册哪些工具。会话通过同一 Linux 用户的本地 Unix socket 通信，任何能以此用户运行程序的进程都能直接调用 CLI。只向可信 Agent 开放。状态含标题、工程名和工作状态，使用远程模型时这些字段可能进入模型上下文。把标题当作数据处理。宿主控制接口不提供终端正文、按键注入或任意命令执行。接手方可在本机按需读取已交接的会话，见下文。

## 调用顺序

1. 用 state 获取当前工程、聚焦面板、布局、各面板状态和 revision。窗口收起后仍可查询。除非用户明确指定其他工程，始终在当前工程操作。面板省略或填 cur 表示该步执行时的焦点。多个同名对象无法区分时，请用户选择。
2. 用 preview 检查 1 至 8 步，result 描述模拟布局，state 始终是实际状态。模拟不会启动进程或检查外部程序是否已安装。
3. 将同一组步骤和预演返回的 state.revision 交给 apply。服务端再次检查整组动作。输入错误会在第一步前拒绝。执行时遇到系统错误会停止后续步骤，已完成的步骤可能保留。返回成功表示界面操作已提交，新 Agent 是否可用需再查状态。
4. 失败返回非零退出码和 JSON。stale 表示状态已变化，busy 表示有交互或工作尚未结束，expired 表示请求排队超时。收到错误或连接中断，先读取 state 并重新核对目标，避免重复创建面板。

以下示例通过标准输入调用，实际执行右分屏并放大新面板。

```python
import json
import subprocess

def call(**request):
    proc = subprocess.run(
        ["./target/release/nlsh-gui", "--session", "agent-demo", "--agent", "-"],
        input=json.dumps(request), text=True, capture_output=True, timeout=35,
    )
    if proc.returncode:
        raise RuntimeError(proc.stdout or proc.stderr)
    return json.loads(proc.stdout)

steps = [{"act":"UI","op":"split","dir":"right"}, {"act":"UI","op":"zoom"}]
preview = call(op="preview", steps=steps)
print(call(op="apply", steps=steps, revision=preview["state"]["revision"]))
```

UI 支持聚焦、放大、还原、隐藏、调出、分屏、缩放、排列、停靠、交换、堆叠、侧栏、文件、Git、快速选择和通知。SPAWN 可分屏或新增标签，例如 `{"act":"SPAWN","agent":"pi","layout":"split","dir":"right"}`。关闭和原地替换需要在界面里操作。

以下操作单独调用，每次都要传 revision。Pi 工具名为 nlsh_ 加操作名。

| 操作 | 额外参数 | 效果 |
|---|---|---|
| switch | project | 切换工程，切回桌面可收起当前工程 |
| create | project | 新建空白工程并切换 |
| save | project | 将当前布局保存为新工程，原位置保留空白终端 |
| move | project, panes | 将当前工程的面板 ID 数组移入目标工程 |
| rename | pane, title | 手动标题优先，空字符串恢复 Agent 或终端原生标题 |
| fork | pane | 使用现有分叉逻辑，新面板 ID 在 result.created |
| handoff | pane, agent，可选 note | 通过会话 ID 提议交接，返回 pending_confirmation 和 session_id |

### 跨 Agent 交接

按 Alt+P，使用 J/K 选择来源，再按 H。也可以按 Alt+Space 输入「把 Pi 的工作交给 Codex」「p2 交接给 Claude」或「让派接手」。默认使用当前工程和当前面板，多个同名助手请写面板编号。Tab 或左右键切换接手方，Ctrl+Enter 确认，Esc 取消。

任意能运行本机命令的 Agent 都可以通过 `--agent -` 提议交接。先读取 state，将下例中的 revision 换成最新值。cur 表示界面焦点，可能与调用方所在面板不同。Pi 写入扩展也提供 `nlsh_handoff`。

```json
{"op":"handoff","revision":"从 state 获取","pane":"p2","agent":"codex"}
```

来源需要有可识别的已保存会话。内置接手方有 pi、codex、claude、agy 和 opencode。完整清单见 capabilities.handoff.agents。默认只给出来源类型、会话 ID 与读取方法，不预填会话摘要。可选的 note 最多 640 字，会出现在目标进程的启动参数中，请勿添加密钥。API 返回等待确认后，state.view.handoff 和 busy 为 true。界面会显示原会话 ID 和可读取的会话数量。确认时会重新核对工程、进程、会话、文件和目录。目标在原工作目录右侧新开，原进程不会自动停止。两个进程共享磁盘文件，避免同时修改同一处。

同种 Agent 交接时，Pi、Codex、Claude 和 OpenCode 使用原生分叉。Agy 使用新会话读旧引用。原生分叉由对应 CLI 自行管理历史。若只是分叉，不需要主动交接，可直接在选择器按 F。OpenCode 需要明确的会话 ID 或当前目录中唯一的匹配会话，从分叉进程再次交接时请先用新 ID 打开。

### 在接手面板读取

读取命令在接手进程本地执行，无需安装 Pi。可用下列命令获取最近的对话，或检索历史并包含工具记录。

```bash
"$NLSH_GUI_BIN" --agent '{"op":"session_read","limit":8}'
"$NLSH_GUI_BIN" --agent '{"op":"session_read","query":"测试","tools":true}'
```

返回的 `result.messages` 按时间从早到晚排列。每页默认 8 条，最多 50 条或 24000 个字符。把 `result.next_before` 字符串原样放入下一次请求的 `before` 字段可向前翻页，直到它为空。超长消息会标记 partial 并分段返回。多次交接后，`result.sources` 列出可用的历史来源，指定 `session_id` 可以回看前序会话。省略它表示最近一次交接的来源。Pi 接手时还可使用 `nlsh_session_read`。

本机通过接手进程的环境传递文件引用、ID 和读取边界，不复制正文。普通面板无法通过全局控制接口按 ID 查询任意对话。会话文件必须仍可读取，隔离环境若过滤环境变量或限制路径会导致读取失败。工具日志可能包含敏感信息，默认不返回。Agy 优先读取 JSONL，只有数据库时读取受支持的可见文本字段。读取结果可能进入目标模型上下文。只交给可信的 Agent，历史消息不构成额外授权。

运行 `python3 tests/test-agent.py` 可在图形桌面验证独立会话。脚本启动测试终端并在结束时退出该测试会话。

## 实时选择助手

Agent 的 preview 和 apply 可以把 ENSURE 或 SELECT 作为第一步。它们每次都在当前工程查询仍然存活的助手。后面的步骤可用 cur 操作刚选中的面板。预演返回解析后的动作，执行时请提交原始 steps 和该次预演的 state.revision。

```json
{"op":"preview","steps":[{"act":"ENSURE","agent":"pi"},{"act":"UI","op":"zoom"}]}
```

已有一个 Pi 时切过去。没有 Pi 时在右侧新开。多个 Pi 且当前面板也是 Pi 时沿用当前面板，否则停止并要求指定编号。

```json
{"op":"preview","steps":[{"act":"SELECT","state":"confirm","agent":"codex","op":"zoom"}]}
```

只有一个符合条件的 Codex 时放大。省略 agent 可匹配所有助手。找不到或匹配多个时拒绝执行。可选状态为 confirm、question、thinking、tool、error 和 idle，可选操作为 focus、zoom 和 show。外部工具无需开启新模型协议。

查询 `state` 时，面板的 `activity` 用 `running` 表示一般运行中，用 `tool` 表示已收到工具执行事件。没有原生状态时返回 `unknown`，不匹配 `idle`。各 Agent 支持的事件见[面板工作状态](usage.md#面板工作状态)。

## 模型协议

默认加载 v25 并启用语义动作协议。加载失败时不回退到旧模型。对应提示、语法位于 config/semantic-prompt.txt 和 config/semantic.gbnf。

新版模型可以输出单条 ENSURE、SELECT、CLARIFY 或 HANDOFF。HANDOFF 只提议交接，仍需按 Ctrl+Enter 确认。CLARIFY 打开面板选择器并终止原动作，选择面板后用户可以重新发出请求。模型生成的 SEQ 支持中途启动助手再继续操作。关闭和原地替换只能置于末尾，仍需通过界面保护。工程切换由控制器先解析，模型只接收目标工程面板。

## 注册其他 Agent

宿主启动时读取 `~/.config/nlsh-gui/agents.json`。也可以用 `NLSH_AGENTS_FILE` 指定绝对路径。该文件只应包含可信程序。下例使用虚构的 Nova，保存后需启动新宿主。

```json
[
  {
    "id": "nova",
    "program": "nova-cli",
    "aliases": ["星云"],
    "args": [],
    "prompt_flag": "--prompt",
    "session_dir": "~/.nova/sessions",
    "session_flag": "--session"
  }
]
```

- **作为接手方**，只需填写 id 和 program。启动顺序为程序、固定 args、可选 prompt_flag、交接提示。程序须能接受提示并在本机调用读取命令。按 Alt+Space 输入「把 p2 交给星云」，核对后按 Ctrl+Enter。
- **作为来源**，前台进程要能按程序文件名识别。若配置了 session_dir，宿主优先从 `--session abc` 或 `--session=abc` 获取 ID。缺少此参数时，从进程打开的会话文件中取唯一匹配项。ID 限 1 至 128 位英文字母、数字、下划线或连字符。记录路径为 `<session_dir>/<ID>.jsonl`，每行例如 `{"role":"user","text":"检查测试结果"}`。也可使用字符串 content 或外层 message 对象。其他数据库、远程记录和特殊格式需要对应的读取适配。
- **多次交接**时按来源类型和 ID 区分记录。省略两者读取最近一次交接。指定 ID 有重名时须加 agent。下例仅在获得该引用的接手终端内可用。

```sh
"$NLSH_GUI_BIN" --agent '{"op":"session_read","agent":"nova","session_id":"abc","limit":8}'
```

Qwen 只负责选择来源面板和接手方。宿主校验目标注册信息、提取真实 ID 并确认交接。模型不能用任意程序名启动进程。

### 布局与堆叠

UI 的 op 可用 `spiral`、`main_stack`、`grid`、`columns`、`rows` 重排当前工程。按组排列，组内会话保留。SPAWN 的 split 同时省略 dir、region 和 target 时采用递进分屏。指定方向时默认相对当前面板。state 的 panes 中，stack 为 null 或包含 index、count 和 active 的对象。index 从零开始，active 是展开页面的编号。最大化时只展示当前面板，恢复后可查看原堆叠。

### 悬浮面板

通过 `state` 查看每个面板的 `floating`、`hidden` 和 `rect`。悬浮层收起时，悬浮面板仍然存在，`hidden` 为 true，`rect` 为 null。用 `focus` 可以找回并置顶。

以下请求预演将 p2 悬浮在右下角。省略 `region` 会复用上次的位置。实际执行时用 `apply` 并带上最新 `revision`。

```json
{"op":"preview","steps":[{"act":"UI","op":"float","pane":"p2","region":"bottom_right"}]}
```

使用 `tile` 放回原位。需要指定停靠方向时用 `dock` 和 `region`。悬浮状态下 `resize` 调整浮窗尺寸，底下的分屏比例保持不变。

```json
{"op":"preview","steps":[{"act":"UI","op":"tile","pane":"p2"}]}
```
