---
base_model: Qwen/Qwen3-0.6B
language:
- zh
tags:
- gguf
- nlsh-gui
---

# nlsh-gui Qwen3-0.6B v25

用于 [nlsh-gui](https://github.com/DDGRCF/nlsh-gui) 的中文面板操作和最近消息标题模型。基于 Qwen3-0.6B 微调，发布格式为 GGUF Q4_K_M。

面板输入包含用户请求、当前工程、焦点与可用面板。输出使用应用的语义动作协议。指代、多步条件和同名目标可能识别错误。使用宿主的预演、校验和交互确认，切勿直接将模型输出作为命令执行。

训练包括合成面板场景、人工修订样本及历史标题任务。v25 训练集共 132,159 条。固定面板回归集的原始输出严格命中 290/338，经过应用回放后命中 315/338。这些是项目回归结果，不能推断所有用户的实际准确率。

只分发最终量化权重与说明。提示和输出协议见 [config](https://github.com/DDGRCF/nlsh-gui/tree/main/config)。
