# Amem 记忆工作台与 Hub / Edge

记忆问答和项目会话是工作台的默认入口。会话侧栏来自实际采集索引，可以按项目和 Agent 查找。回答给出会话、记忆和 Wiki 来源，支持回查和召回回放。本机的 Pi 执行入口独立打开。

## 本机使用

在 `amem/` 启动 Daemon 并运行 Vite 工作台。已有 Daemon 可以直接使用。

```sh
cargo run --locked -- daemon start
```

在另一个终端中，从 `amem/harness/pi/ui/` 执行：

```sh
npm ci
npm run dev
```

浏览器打开 `http://127.0.0.1:5173`，在连接设置中录入数据目录的 `daemon.token`。Pi 执行模式使用 `amem/harness/pi/` 中的 Node 依赖和 Pi 模型配置。记忆问答使用 Rust Daemon 的现有 `llm` 配置，在模型不可用时展示索引摘要。

## Hub 与 Edge

先在工作台目录执行 `npm ci` 和 `npm run build`。回到 `amem/`，构建并启动 Hub：

```sh
cargo build --locked
amem hub --bind 127.0.0.1:47320 --data ./hub-data --ui ./harness/pi/ui/dist
```

Hub 提供工作台和同源 API。远程访问通过 HTTPS 反向代理指向 Hub 的回环地址。可用 `AMEM_HUB_REGISTRATION_KEY` 控制账号注册，也可用全局 `--config` 指定服务配置。浏览器使用 Secure、HttpOnly 会话 Cookie，设备密钥与浏览器会话独立签发。

登录后从「机器管理」签发一次性配对码。在目标电脑运行页面给出的命令：

```sh
amem machine enroll --hub https://amem.example.org --code <配对码>
amem edge start
amem machine status
```

Edge 继续监听本机回环地址。每个 Edge 使用本机数据目录内的配对文件及同步游标。开通 Edge 后，新建的会话记录和压缩记忆开始进入同步队列。队列包含摘要、关键词和来源信息。Git 项目使用归一化的远程仓库指纹，局部绝对路径和记忆原文字段留在本机。普通 Daemon 或 Edge 的项目索引都取决于本机配置、采集适配器及已经观察到的日志。

模型组优先使用本机 YAML，缺省组在 Edge 启动时通过已配对机器身份取账号的个人模型配置。远端获取模型凭据使用 HTTPS。原始会话提炼要求可用的本机回环 LLM，例如 `http://127.0.0.1:11434/v1`。本机模型不可用时，采集窗口留在 Edge 队列里。调整配置后重启 Edge 继续处理。

Hub 同步精简记忆和会话元数据，并从同步来的事实建立简短摘要。旧 Edge 的原文提炼接口返回 HTTP 410。已经只写到 Hub 而没有进入同步事件的历史提炼，需要按原来源核对归属后回迁。

从原始历史摘录生成 Wiki 也使用本机回环 LLM。没有本机模型时，可以用 `amem history wiki --index-only` 在本机生成摘录索引。

## 实施状态

- Hub 已实现用户登录、设备配对、租户数据隔离、设备心跳与吊销。
- Edge 已实现会话和记忆创建事件的离线增量同步、去重、来源追溯和接收后的图谱刷新。各租户 Wiki 存储、索引和会话关联的读取路径独立。
- 待完成的架构项包括跨设备 Wiki 修订与冲突合并、记忆反馈与更新事件同步、Hub 向 Edge 分发向量，以及每个 Agent 的远程采集规则。
- 工作台使用已采集的会话和记忆回答问题。索引摘要和上报时间可用来了解已记录的活动，Agent 的实时进程状态与未接入的历史记录仍需后续接入。
