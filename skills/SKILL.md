---
name: shared-local-memory
description: 访问本机双工共享记忆（amem）与跨 Agent 会话进展；日常记忆由后台守护进程自动采集压缩，无需手动维护。
---

# 本机共享记忆使用指南

本机后台守护进程（`amem daemon`）会自动从各 Agent 的会话日志中提炼与压缩记忆，**你不需要在每次任务结束后手动保存日常进度**。只需在以下三个时机调用 `amem`：

1. **接手复杂任务或遇到报错前，先做双工检索**：
   `amem recall "<任务简述>" --keywords "<2到5个核心词>"`
   - 若命中 `wiki_hits`，按返回的 `headings` 精准读取对应章节：`amem wiki read <slug> --section "<章节名>"`。
2. **需要衔接其他 Agent / 会话的工作时，直接跨会话查看**：
   - 运行 `amem session ls` 查看本机其他活跃会话（如 `codex`、`dsh`）的专项任务；
   - 运行 `amem session peek <session_id>` 获取对方滚动压缩后的最新进展与踩坑记录。
3. **仅当用户明确要求“记住这条规矩/偏好”时，才手动显式写入**：
   `amem remember "<精炼结论>" --keywords "<3到5个核心词>" --scope <global|project>`
