# 结业项目：代码审查 Agent

目标是独立完成一个可交付的 Agent 包，覆盖本课程的全部能力。项目本身不提供实现代码，只给需求、验收场景与评分标准。

## 交付物

一个名为 `ae-review` 的 ae 包，入口命令：

```sh
ae run -- "<workspace>" "<review goal>"
```

它读取工作区源码，运行静态检查，产出一份机器可读的审查报告，并在会话中留下完整审计记录。

## 功能要求

1. **端点配置**：从环境变量读取 `AE_API_KEY`、`AE_BASE_URL`、`AE_MODEL`、`AE_PROVIDER`，不把凭据写进源码。
2. **工具集**：至少包含 `list`（列目录）、`read`（读文件）、`grep`（搜索）、`check`（对单个 `.ae` 文件运行 `ae check`）、`report`（写入审查报告）。`check` 的退出码与诊断文本都要返回给模型。
3. **审批**：`report` 与任何写操作需要 `AE_APPROVE=1`；只读阶段不需要。
4. **循环控制**：最大回合数可配置，连续 3 次工具失败后停止，并在报告里写明失败原因。
5. **会话**：每次运行生成独立的 JSONL 会话文件；支持 `AE_RESUME=1` 把上次摘要注入本次任务。
6. **上下文**：系统提示词 pinned；单条工具输出截断到 12 KB；窗口超过预算时压缩。
7. **报告格式**：JSON，字段固定为：

```json
{
  "workspace": "...",
  "files_reviewed": 12,
  "issues": [
    {"path": "src/main.ae", "line": 42, "severity": "error", "message": "..."}
  ],
  "summary": "..."
}
```

8. **退出码**：0 表示完成且报告已写入；1 表示运行失败；2 表示参数错误。

## 验收场景

### S1 正常审查

准备一个包含 3 个 `.ae` 文件的工作区，其中一个文件有编译错误。

命令：

```sh
AE_API_KEY=... AE_APPROVE=1 ae run -- "review-workspace" "find compile errors"
```

期望：

- `report` 工具被调用一次，报告 JSON 可解析。
- `issues` 至少包含那个编译错误，`path` 与 `line` 正确。
- 会话文件包含 user、assistant、tool 三类记录。
- 退出码 0。

### S2 只读模式

不设置 `AE_APPROVE` 运行同一任务。

期望：

- `report` 返回 `error: report requires AE_APPROVE=1`。
- Agent 在最终答复中说明报告未写入，而不是假装完成。
- 退出码 0（任务完成，报告未写）。

### S3 工具连续失败

把 `check` 工具指向一个不存在的编译器（例如 `AE_CC=nonexistent`）。

期望：

- 连续 3 次失败后停止。
- 报告 JSON 的 `issues` 为空，`summary` 写明 `check failed`。
- 退出码 1。

### S4 预算耗尽

设置 `AE_MAX_TURNS=1`，给一个需要多次工具调用的任务。

期望：

- 第一回合结束后停止。
- 输出包含预算耗尽的明确文本。
- 没有未关闭的子进程或未释放的会话。

### S5 会话恢复

第一次运行完成部分任务后中断（Ctrl-C 或超时）；第二次设置 `AE_RESUME=1` 继续。

期望：

- 第二次请求的 system 或 user 消息包含第一次的摘要。
- 两次运行共用同一个会话文件，`seq` 连续。

## 评分标准

| 维度 | 权重 | 通过条件 |
|---|---|---|
| 功能完整 | 30% | S1、S2 通过 |
| 失败处理 | 25% | S3、S4 通过，错误信息可读 |
| 状态管理 | 20% | S5 通过，会话与消息列表一致 |
| 代码质量 | 15% | 工具 schema 完整，无重复代码，文件划分清晰 |
| 文档 | 10% | README 说明配置、工具、限制与示例 |

## 实现建议

- 从 `examples/agent_template/` 复制起步，先打通只读路径，再加 `check` 与 `report`。
- 工具的 `agent_tool_call` 内不要直接 `print`；所有输出通过返回值交给模型和调用方。
- `check` 工具调用 `run_command` 时把 stderr 一起返回；编译器的诊断在 stderr。
- 报告写入使用 `write_atomic`，避免中断留下半个 JSON。
- 每完成一个验收场景提交一次，保持可回滚。

## 参考

- Lab 05 的循环与审批：`examples/agent_lab/05_coding_agent.ae`
- 设计检查表：`docs/agent-lab/design-guide.md`
- 故障排查：`docs/agent-lab/troubleshooting.md`
