<p align="center">
  <img src="apps/web/public/branding/logo.svg" alt="ErGent Logo" width="160" height="160" />
</p>

# ErGent

ErGent 是一个浏览器里的个人开发工作台，用于集中访问多台设备上的真实 Shell 终端。服务端（Server）提供网页和设备管理，客户端（Agent）运行在开发机器上并主动连接服务端；你可以在网页终端中使用该机器已安装的 Codex、Claude Code、OpenCode 等 CLI。

支持多设备、终端卡片、断线重连、单写入者接管，以及终端重命名、配色、明暗主题和中英文界面。

工作区按 **会话** 和 **终端** 分栏。手机和电脑都可以按设备新建 Codex 会话，选择模型、推理强度、速度和执行权限，发送文字、图片、PDF 等附件，在任务执行中追加要求，并直接回答问题或处理审批。使用这些会话功能需要更新网页、Server 和 Agent，并在设备上安装并登录支持 `app-server` 的 Codex CLI。[会话使用说明](docs/behavior.md#codex-图文会话)

从 v2.1.0 起，可以在「新建会话」里选择 **Google Antigravity** 或 **Claude Code**。两者使用所选设备上的 CLI，可连续对话、发送附件、查看流式回复和处理工具审批。[设备准备与使用步骤](docs/behavior.md#google-antigravity-和-claude-code-会话)

**ErCode** 可使用和 Codex 相同的网页会话控件。选择 ErCode 会读取该设备的 ErCode 模型列表，也可以从「本机 ErCode 项目」打开已有对话。[ErCode 配置说明](docs/behavior.md#ercode-会话)

服务端程序为 `ergent-server`，客户端程序为 `ergent-client`；Windows 下分别为 `ergent-server.exe` 和 `ergent-client.exe`。

A personal development workspace in your browser, with native Agents exposing real shell terminals across your devices.

**当前版本：v2.2.0** · [下载发布包](https://github.com/erquren/ErGent/releases/tag/v2.2.0) · [v2.2.0 源码](https://github.com/erquren/ErGent/tree/v2.2.0) · [Docker Hub](https://hub.docker.com/r/erquren/ergent)

v2.2 系列的原生包覆盖 Windows、Linux、macOS 的 x86_64 和 ARM64。从 v2.3.0 起，macOS 只提供 Apple Silicon（ARM64）安装包，Intel Mac 可使用 v2.2 系列。Windows 和 Linux 继续提供两种架构。Docker 镜像支持 Linux amd64 / arm64，具体标签以实际发布结果为准。

## v2.2.0 更新内容

- 原生服务端和客户端可以分别用 `ergent-server run --autoupdate` 和 `ergent-client run --autoupdate` 启用空闲自动升级。普通 `run` 默认关闭更新检查。
- 更新器从 GitHub Release 下载对应平台的安装包，校验 SHA-256。终端仍在运行、对话正在执行或等待审批和回答时，继续使用当前版本。
- 从 v2.1.0 首次接入需在任务结束后手动安装完整的 v2.2.0 原生包。Docker 部署继续手动升级。[升级指南](docs/upgrade.md)

## v2.1.0 更新内容

- 网页会话支持 Codex、ErCode、Claude Code 和 Google Antigravity。每个会话沿用所选设备上的 CLI、工作目录和权限设置。
- 在聊天框输入 `/` 可查看当前工具提供的命令、说明和参数提示。可直接在聊天里打开原生终端，使用交互式命令。
- Codex 会话新增代码审查、侧边聊天、分支、上下文压缩和可撤销的只读文字快照。助手回复支持 Markdown。

从 v2.0.0 升级的步骤见[升级指南](docs/upgrade.md)。

## v2.0.0 更新内容

- 在网页上按设备创建 Codex 会话，选择模型、推理强度和执行权限，发送附件、追加要求、处理审批。
- 在「会话」中打开「本机 Codex 项目」，浏览设备上的项目和已有对话，读取历史并继续同一会话。
- 支持可选的 Pocket ID 单点登录，可将登录身份关联到已有设备所有者。配置步骤见[服务端的 Pocket ID 接入说明](docs/server.md#可选接入家庭站点的-pocket-id)。

从 v1.7.0 升级时，Server 会迁移数据库以保存会话、设置和同步记录。升级前请备份数据库和 Agent 配置，并保存正在运行的终端任务。详见[升级指南](docs/upgrade.md)。

## v1.7.0 Changelog：设备排序、稳定布局与终端可读性

- **设备拖动排序**：左侧设备列表可拖动调整顺序；按账号保存在当前浏览器，新设备追加显示。此顺序不跨浏览器或设备同步。
- **中英文布局一致**：固定常用控件的布局尺寸与间距，减少切换语言时的页面跳动，并补充双语布局回归测试。
- **绿色背景抑制**：新增终端颜色选项，改善 SSH 中部分可写目录的绿色背景可读性。它处理 ANSI 颜色，不修改远端权限或 `LS_COLORS`，也可能影响其他程序使用的相同颜色。
- **完整保留 v1.6.0 终端恢复修复**：Agent 统一应答终端查询，避免 Codex 类应用切换、恢复时停滞；保留快照行末颜色修复与多窗口回归。

### 1.7.0 下载、Docker 与升级

原生包为 `ergent-1.7.0-<平台>-<架构>`，提供 Windows、Linux、macOS 的 x86_64 / ARM64 包及 `.sha256`、`SHA256SUMS` 校验文件；实际产物以 [v1.7.0 发布页](https://github.com/erquren/ErGent/releases/tag/v1.7.0) 为准。

Docker 独立发布到 `erquren/ergent:1.7.0`，支持 Linux amd64 / arm64，不自动更新 `latest`。原生发布成功不等于 Docker 发布成功，镜像可用性以独立 Docker 流水线结果为准。

升级前备份数据库、Agent 配置并保存终端工作，更新 Server、Agent 和网页后刷新浏览器。**重启 Agent 会结束它管理的终端。** 从 1.6.0 升级没有新增数据库迁移，协议仍为 `ergent.preview.v3`；从更早版本升级另见 [升级指南](docs/upgrade.md)。发布不会自动升级正在运行的设备。

## v1.6.0：Codex 类终端切换与查询恢复（历史说明）

- 修复 Codex 类终端应用在切换终端、恢复画面或没有网页观看时，因等待光标位置查询回复而停滞的问题。客户端（Agent）统一处理光标位置、终端状态和基本设备属性查询，不再依赖网页是否正在观看。
- 已处理的查询不会在网页回放时重复应答，多个窗口观看同一终端也不会重复发送回复；保留单写入者租约和输入不自动重发规则。
- 修复快照恢复在行末延迟换行时可能污染文字颜色的问题。
- 补充真实 PTY 与 Codex 类 TUI 回归，覆盖无人观看、快速切换、尺寸变化、多个窗口观看，以及恢复后的输入和差分重绘。

### 下载与校验

从 [v1.6.0 发布页](https://github.com/erquren/ErGent/releases/tag/v1.6.0) 下载与运行机器匹配的原生包。每个包均包含 Server、Agent、网页和启动脚本；可以分别在服务端机器和开发机器上运行所需组件。

- Windows：`ergent-1.6.0-windows-x86_64.zip` / `ergent-1.6.0-windows-arm64.zip`
- Linux：`ergent-1.6.0-linux-x86_64.tar.gz` / `ergent-1.6.0-linux-arm64.tar.gz`
- macOS：`ergent-1.6.0-macos-x86_64.tar.gz`（Intel）/ `ergent-1.6.0-macos-arm64.tar.gz`（Apple Silicon）

发布页同时提供每个包的 `.sha256` 和汇总 `SHA256SUMS`。发布流水线已通过三系统 Rust 检查、137 项浏览器测试、发布工具测试，以及六个平台的原生测试、打包和完整性校验：[查看发布检查](https://github.com/erquren/ErGent/actions/runs/42764502241)。回归使用 Codex 类 TUI 测试程序，不代表对所有 CLI 版本和使用场景的保证。

### 从 1.5.0 升级

1. 备份实际使用的数据库、Agent 配置和部署配置，先保存或结束终端任务。**重启 Agent 会结束它管理的运行中终端。**
2. 使用对应平台的 1.6.0 原生包更新 Server、网页和 Agent，继续使用原数据库路径与 Agent 配置。无需重新注册，没有新增数据库迁移，协议仍为 `ergent.preview.v3`。
3. 启动后刷新网页。查询修复在 Agent 中，**仅更新网页不能获得完整修复**；发布新包不会自动升级或重启已有设备。

详细步骤见 [v1.6.0 升级文档](https://github.com/erquren/ErGent/blob/v1.6.0/docs/upgrade.md) 和 [发布包使用说明](https://github.com/erquren/ErGent/blob/v1.6.0/scripts/release/README.md)。从源码构建本发布版时请使用 `v1.6.0` 标签，不要假定默认分支与已发布包完全一致。

Docker 镜像独立发布；本次原生包发布不代表 `erquren/ergent:1.6.0` 镜像已可用，标签以实际发布结果为准。

## v1.5.0：终端翻页与弹窗交互（历史说明）

- 触控设备增加“上一页 / 下一页 / 回到最新”：普通终端翻看本地保留的记录，全屏应用发送 PageUp、PageDown、End；翻页不会自动打开键盘。
- Ctrl、Ctrl+C 和 Tab 收入“更多”，主要快捷键保持同一行；桌面鼠标设备隐藏触控快捷键栏。
- 收紧顶部栏和终端标题区，增加可用终端显示空间。
- 统一修复 8 类模态弹窗的误关闭：点击外部或从内部拖到外部松开都不会关闭，使用弹窗内按钮或 Esc 退出。

Docker 版本标签为 `erquren/ergent:1.5.0`，不自动提供 `latest`。部署、升级和终端历史边界见下方文档。

## v1.4.0：手机终端操作与复制（历史说明）

- 手机端上下滑动浏览终端记录，点击终端不自动弹出输入法；使用常驻的“键盘 / 收起键盘”按钮控制输入，输入时收起顶部操作区以腾出显示空间。
- 手机和桌面均支持手动收起、展开左侧设备列表。
- 点击终端底部“复制”，在固定的文本面板中长按选取片段或复制全部；普通输出支持“当前画面”和“已有滚动记录”，保留代码缩进并合并终端自动折行。
- Codex 等应用使用全屏模式时，仅能复制当前画面；已覆盖、清除或丢失的内容不在复制范围内，也不代表完整 AI 对话记录。普通终端最多保留 2,000 行滚动历史，尺寸变化或重新同步可能重置历史。
- 支持局域网 / Tailscale HTTP 下的复制回退；浏览器拒绝一键复制时，可使用手机系统的选字复制菜单。

## 使用文档

- [服务端启动](docs/server.md)
- [客户端（Agent）启动](docs/agent.md)
- [Docker 部署](docs/docker.md)
- [命令与参数参考](docs/cli.md)
- [升级与平台要求](docs/upgrade.md)
- [开发、测试与 CI/CD 发布](docs/development.md)
- [运行行为与使用边界](docs/behavior.md)
