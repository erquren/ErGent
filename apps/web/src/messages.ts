// Canonical UI copy → English. Product names and terminal output are never translated.
export const english: Record<string, string> = {
  "隐藏 ANSI 绿底": "Hide ANSI green backgrounds",
  "影响所有使用标准 ANSI 绿色背景的程序；关闭后恢复原样。":
    "Applies to every app using the standard ANSI green background. Turn off to restore it.",
  "排序 {name}，使用上下方向键移动": "Reorder {name}; use arrow keys to move",
  "拖动排序，或使用上下方向键": "Drag to reorder, or use the arrow keys",
  "{name} 已移动到第 {position} 位": "{name} moved to position {position}",
  终端翻页: "Terminal navigation",
  上一页: "Previous page",
  下一页: "Next page",
  回到最新: "Back to latest",
  "向当前应用发送 {key}": "Send {key} to the current app",
  复制终端内容: "Copy terminal content",
  关闭复制面板: "Close copy panel",
  复制范围: "Copy range",
  当前画面: "Current view",
  已有滚动记录: "Retained history",
  终端选中文字: "Terminal selection",
  待复制文本: "Text to copy",
  全选: "Select all",
  复制选中文字: "Copy selected text",
  复制全部文本: "Copy all text",
  "请长按选中的文字，使用系统菜单复制。":
    "Long-press the selected text and copy using the system menu.",
  "全屏应用（如 Codex）仅提供当前画面，已被覆盖的内容不在此处。":
    "Full-screen apps (such as Codex) provide only the current screen. Overwritten content is not available here.",
  "仅包含终端当前保留的记录，不包含已清除或丢失的历史。":
    "Includes only records currently retained by the terminal, not cleared or lost history.",
  "内容已固定，可长按选字，不会随新输出移动。":
    "This text is frozen. Long-press to select without new output moving it.",
  收起设备列表: "Collapse device list",
  展开设备列表: "Expand device list",
  "查看 {name} 的终端": "View terminals on {name}",
  查看终端: "View terminals",
  关闭终端列表: "Close terminal list",
  "展开 {name} 的终端": "Expand terminals on {name}",
  "收起 {name} 的终端": "Collapse terminals on {name}",
  设备管理: "Device management",
  管理设备: "Manage device",
  "管理 {name}": "Manage {name}",
  关闭设备管理: "Close device management",
  移除设备: "Remove device",
  "正在移除…": "Removing…",
  "移除「{name}」？": "Remove “{name}”?",
  "将断开连接并撤销接入权限，再次使用需要重新注册。设备上的文件不会删除。":
    "This disconnects the device and revokes its access. Register it again to reconnect. Files on the device will not be deleted.",
  "该设备有 {count} 个未结束的终端，移除后将无法通过工作台访问。这不会结束设备上的任务。":
    "This device has {count} active terminals. Removing it prevents workspace access but does not stop tasks on the device.",
  "该设备有 {count} 个未结束的终端，移除后将无法通过工作台访问。这不会结束设备上的任务。_one":
    "This device has {count} active terminal. Removing it prevents workspace access but does not stop tasks on the device.",
  登录: "Sign in",
  "使用 Pocket ID 登录": "Sign in with Pocket ID",
  "Pocket ID 登录未完成，请重试。": "Pocket ID sign-in did not complete. Try again.",
  远程终端: "Remote terminals",
  "在浏览器中访问你的设备终端。":
    "Access your devices’ terminals in your browser.",
  暂无设备: "No devices yet",
  在线设备: "Online devices",
  运行中的终端: "Running terminals",
  更多快捷键: "More shortcuts",
  收起快捷键: "Collapse shortcuts",
  状态未知: "Status unknown",
  "终端状态未知 · 无法确认进程退出或最后输出":
    "Terminal status unknown · Process exit and final output could not be confirmed",
  "输入队列已满，不会自动重发":
    "Input queue is full; input will not be resent.",
  "终端已退出 · 最后输出已接收": "Terminal exited · Final output received",
  "终端已退出 · 最后输出可能不完整":
    "Terminal exited · Final output may be incomplete",
  关闭已结束的终端视图: "Dismiss finished terminal",
  "终端已退出 · 正在接收最后输出": "Terminal exited · Receiving final output",
  "输出较快，稍后恢复画面；仍可输入以停止任务":
    "Output is fast; resyncing shortly. Input remains available to stop the task.",
  "输入结果未确认，不会自动重发":
    "Input delivery is unconfirmed; it will not be resent.",
  历史已重置: "History reset",
  "已恢复当前画面；较早滚动历史不可用":
    "Current screen restored; older scrollback is unavailable",
  网页外观: "Appearance",
  外观: "Appearance",
  "选择此刻的光线。": "Choose your preferred light.",
  跟随系统: "Use device settings",
  白天模式: "Light mode",
  黑夜模式: "Dark mode",
  设备: "Device",
  请先接入一台在线设备: "Connect a device first.",
  "开发现场，": "Your workspace,",
  随时在场: "always with you",
  "。": ".",
  "让每一台开发机，都成为浏览器里的工作台。":
    "Bring every development machine into your browser.",
  "真实终端，本机运行，随时继续。":
    "Real terminals. Local processes. Pick up anywhere.",
  进入你的工作台: "Open your workspace",
  "使用此服务器上的账户登录。": "Sign in with your account on this server.",
  首次使用: "FIRST-TIME SETUP",
  创建首个账户: "Create your first account",
  创建账户: "Create account",
  "正在创建账户…": "Creating account…",
  "正在登录…": "Signing in…",
  "此服务器尚未设置账户。完成初始化后即可登录工作台。":
    "This server has no account yet. Set it up to sign in to your workspace.",
  提交前请确认: "Before you create an account",
  "使用 HTTPS，或已配置的 localhost / 127.0.0.1 回环 HTTP。远程可用 SSH 隧道，但服务器必须看到回环连接。":
    "Use HTTPS or configured localhost / 127.0.0.1 loopback HTTP. For remote access, an SSH tunnel must reach the server over loopback.",
  "浏览器地址须与 --origin 的协议、主机和端口完全一致；localhost 与 127.0.0.1 不等同。":
    "Your browser URL must match --origin exactly: scheme, host and port. localhost and 127.0.0.1 are different hosts.",
  "dev-http 不允许远程 HTTP 初始化；Docker 端口映射也可能是非回环连接。":
    "dev-http does not allow remote HTTP setup. Docker port mapping may still use a non-loopback connection.",
  "也可在服务器终端对同一数据库运行 admin-create。CLI 仅替代初始化；请通过 HTTPS 或受保护的回环 / SSH 页面登录，勿在远程明文 HTTP 输入密码。":
    "Alternatively, run admin-create in the server terminal with the same database. CLI creation only replaces setup; sign in over HTTPS or protected loopback / SSH. Never enter passwords over remote plain HTTP.",
  确认密码: "Confirm password",
  一次性初始化码: "One-time setup code",
  "初始化码仅在服务器交互式终端显示，15 分钟内有效。需要新码时，对同一数据库运行 setup-code。创建首个账户后失效。":
    "The code is shown only in the server’s interactive terminal and lasts 15 minutes. For a new code, run setup-code with the same database. It expires after the first account is created.",
  "用户名须为 1–120 UTF-8 字节，不能含首尾空白或控制字符":
    "Username must be 1–120 UTF-8 bytes, without leading/trailing whitespace or control characters",
  "密码须为 12–1024 UTF-8 字节": "Password must be 12–1024 UTF-8 bytes",
  两次输入的密码不一致: "Passwords do not match",
  "用户名必须为 1–120 字节，不能包含控制字符或首尾空白":
    "Username must be 1–120 UTF-8 bytes, without leading/trailing whitespace or control characters",
  "密码长度必须为 12–1024 字节": "Password must be 12–1024 UTF-8 bytes",
  "首次设置必须使用已配置的本机 HTTP 或 HTTPS 来源":
    "First-time setup requires a configured localhost HTTP or HTTPS origin",
  "初始化码无效或已过期；请在服务器终端运行 setup-code 获取新码":
    "The setup code is invalid or expired. Run setup-code in the server terminal for a new code",
  "初始化尝试过多，请稍后重试":
    "Too many setup attempts. Please try again later",
  "首次账号设置已完成，请登录":
    "First-account setup is complete. Please sign in",
  "首个账户已创建。请使用刚设置的密码登录。":
    "Your first account is ready. Sign in with the password you just set.",
  "初始化已完成。请使用已创建的账户登录。":
    "Setup is already complete. Sign in with an existing account.",
  "正在检查工作台…": "Checking your workspace…",
  "正在连接服务器，请稍候。": "Connecting to the server. Please wait.",
  暂时无法连接工作台: "Cannot connect to your workspace",
  "无法确认账户状态，请检查服务器与网络后重试。":
    "Could not check account status. Check the server and your connection, then try again.",
  重试连接: "Try again",
  "无法连接服务，请检查连接后重试。":
    "Cannot connect to the server. Check your connection and try again.",
  用户名: "Username",
  密码: "Password",
  连接工作台: "Sign in",
  关闭设备列表: "Close device list",
  设备与终端: "Devices and terminals",
  你的开发控制台: "Your development console",
  接入设备: "Connect device",
  重命名设备: "Rename device",
  "离线 · 上次状态": "Offline · Last known state",
  暂无终端: "No terminals yet",
  "还没有接入设备。": "No devices connected yet.",
  "安装 Agent 后即可开始。": "Install the Agent to get started.",
  新建终端: "New terminal",
  退出登录: "Sign out",
  "设备 / 终端": "Devices / Terminals",
  工作台已连接: "Workspace connected",
  重新连接中: "Reconnecting",
  台设备在线: " devices online",
  关闭提示: "Dismiss",
  重命名终端: "Rename terminal",
  "结束该终端及其任务？": "End this terminal and its tasks?",
  确认结束: "End terminal",
  取消: "Cancel",
  结束终端: "Close terminal",
  "离线 · 上次状态：": "Offline · Last state: ",
  等待任务: "Ready for a task",
  "Codex 状态接入说明": "About Codex status",
  让任务状态与你同步: "Stay in sync with your tasks",
  "在新终端中执行一次：": "Run once in a new terminal:",
  "通过以下命令启动 Codex，并在 /hooks 中信任新增 hooks：":
    "Start Codex with this command, then review and trust the new hooks in /hooks:",
  "只同步状态，不上传提示词或回答。Windows 命令适用于 cmd。":
    "Only status is shared, never prompts or responses. Windows commands use cmd.",
  终端配色: "Terminal colors",
  "为这个终端选择一种氛围。": "Choose a palette for this terminal.",
  "终端运行在你的设备上 · 关闭网页不会结束任务":
    "Runs on your device · Closing this page keeps your tasks running",
  "所有设备，一个工作台": "Every device. One workspace",
  "选择一个终端继续工作，或开启新的开发会话。":
    "Pick a terminal to continue, or start a new session.",
  在线开发设备: "Connected development devices",
  可以继续的会话: "Sessions ready to resume",
  工作留在本机: "Your work stays local",
  "浏览器只是入口。代码与进程":
    "The browser is your window. Code and processes",
  "始终在你的设备上运行。": "always run on your own devices.",
  你的设备: "Your devices",
  个终端: " terminals",
  接入一台开发机: "Connect a development machine",
  "macOS、Linux 或 Windows": "macOS, Linux or Windows",
  从一个真实终端开始: "Start with a real terminal",
  "接入设备后，可以直接运行 codex、claude、opencode，或你熟悉的任何终端工具。":
    "Connect a device and run Codex, Claude Code, OpenCode, or any familiar terminal tool.",
  工具通知: "Tool notifications",
  关闭工具通知: "Dismiss notification",
  关闭弹窗: "Close dialog",
  终端名称: "Terminal name",
  "修改显示名称，不会中断终端或正在运行的任务。":
    "Changing the name does not interrupt the terminal or its tasks.",
  保存名称: "Save name",
  设备名称: "Device name",
  "名称保存在服务器，设备离线或重连后仍然保留。":
    "Names are saved on the server and survive disconnections.",
  设备上的工作目录: "Working directory on device",
  "创建设备默认 Shell，随后可直接输入 AI CLI 命令。":
    "Opens the device's default shell, ready for your AI CLI commands.",
  创建并连接: "Create and connect",
  "在目标设备上运行 Agent 注册命令，然后输入下面的一次性凭据。凭据 10 分钟内有效。":
    "Run the Agent enrollment command on your device, then enter the one-time token below. It expires in 10 minutes.",
  '--name "我的开发机"': '--name "My development machine"',
  一次性注册凭据: "One-time enrollment token",
  "复制失败，请手动复制": "Copy failed. Please copy manually.",
  复制: "Copy",
  注册后运行: "After enrollment, run ",
  "。使用默认配置路径时，在同一目录运行两条命令。":
    ". When using the default config path, run both commands from the same directory.",
  "完成，等待设备连接": "Done, waiting for the device",
  "正在同步终端…": "Syncing terminal…",
  "连接已断开，本机任务继续运行":
    "Disconnected. Tasks keep running on your device.",
  "输出较快，重新连接以同步画面…":
    "High output volume. Reconnecting to sync the screen…",
  "只读 · 可以接管此终端": "Read-only · You can take control",
  "输出序列缺失，正在重新同步…": "Output gap detected. Resyncing…",
  "已连接 · 输入在设备上执行": "Connected · Input runs on your device",
  "只读 · 其他窗口可能正在操作": "Read-only · Another window may be in control",
  "连接中断：部分输入结果未知，未自动重发":
    "Disconnected. Some input is unconfirmed and was not resent.",
  "连接中断，任务继续运行": "Disconnected. Tasks keep running.",
  "输入尚未确认，已暂停连接；不会自动重发":
    "Input unconfirmed. Connection paused; input will not be resent.",
  终端快捷键: "Terminal shortcuts",
  键盘: "Keyboard",
  收起键盘: "Hide keyboard",
  "选择 Ctrl 组合键": "Choose a Ctrl shortcut",
  "选择组合键 · 再点 Ctrl 取消": "Choose a key · Tap Ctrl again to cancel",
  接管终端: "Take control",
  跟随网页: "Match appearance",
  经典黑: "Classic dark",
  经典白: "Classic light",
  "Solarized 浅色": "Solarized light",
  "已启动 · 等待任务": "Started · Ready",
  处理中: "Working",
  等待确认: "Awaiting approval",
  本轮已完成: "Turn complete",
  已中断: "Interrupted",
  进程异常退出: "Process failed",
  已退出: "Exited",
  正在结束: "Terminating",
  "正在结束 · 等待进程退出": "Terminating · Waiting for the process to exit",
  运行中: "Running",
  离线: "Offline",
  在线: "Online",
  语言: "Language",
  界面语言: "Language",
  跟随设备: "Use device language",
  终端: "Terminal",
  "重命名 {name}": "Rename {name}",
  "在 {name} 新建终端": "New terminal on {name}",
  "打开 {name}": "Open {name}",
  "方向{key}": "Arrow {key}",
  "发送 Ctrl+{key}": "Send Ctrl+{key}",
  无法连接服务: "Cannot connect to the server",
  "请求失败 ({status})": "Request failed ({status})",
  操作失败: "Operation failed",
  "结果尚未确认，请检查会话列表。操作 ID：{id}，不要重复提交。":
    "Result unconfirmed. Check your sessions. Operation ID: {id}. Do not submit again.",
  "操作尚未确认：{id}，请检查会话列表。":
    "Operation {id} is unconfirmed. Check your sessions.",
  账号或密码错误: "Incorrect username or password",
  请求来源不匹配: "Request origin does not match",
  请刷新登录状态: "Refresh the page to renew your sign-in",
  设备离线: "Device is offline",
  设备连接不可用: "Device connection unavailable",
  需要登录: "Please sign in",
  资源不存在: "Resource not found",
  内部错误: "Internal server error",
  "名称须为 1–120 个字符，且不能包含控制字符":
    "Names must contain 1–120 Unicode characters and no control characters",
  "设备名须为 1–120 个字符，且不能包含控制字符":
    "Device names must be 1–120 characters without control characters.",
  "终端名称须为 1–120 个字符，且不能包含控制字符":
    "Terminal names must be 1–120 characters without control characters.",
  请选择有效的终端名称或配色: "Choose a valid terminal name or palette.",
  "注册凭据过多，请等待过期":
    "Too many enrollment tokens. Wait for them to expire.",
  无效设备信息: "Invalid device information",
  "最多接入 20 台设备": "Up to 20 devices are supported",
};
Object.assign(english, {
  请登录或检查凭据: "Please sign in or check your credentials",
  服务内部错误: "Internal server error",
  "创建结果缺少会话信息，请刷新会话列表":
    "The create result is missing session details. Refresh the session list.",
  "终端名称应为 1–120 字节": "Terminal names must be 1–120 bytes",
  无效工作目录: "Invalid working directory",
  终端尺寸超出范围: "Terminal dimensions are out of range",
  工作目录必须是存在的绝对路径:
    "The working directory must be an existing absolute path",
  "会话 ID 与已有配置冲突":
    "Session ID conflicts with an existing configuration",
  已达到会话上限: "Session limit reached",
  "无法启动 Shell": "Unable to start the shell",
  会话不存在: "Session not found",
  观看者数量已达上限: "Viewer limit reached",
  请先连接正在运行的终端: "Connect to a running terminal first",
  "无效输入 ID": "Invalid input ID",
  输入过大: "Input is too large",
  "先前输入结果未知，不会自动重发":
    "Previous input is unconfirmed and will not be resent",
  写入权已过期或被其他窗口接管:
    "Write access expired or another window took control",
  "需要 UUID Idempotency-Key": "A UUID idempotency key is required",
  同一幂等键不能使用不同参数:
    "An idempotency key cannot be reused with different parameters",
});
Object.assign(english, {
  "{count} 台设备在线": "{count} devices online",
  "{count} 台设备在线_one": "{count} device online",
  "{count} 个终端": "{count} terminals",
  "{count} 个终端_one": "{count} terminal",
  不兼容的协议: "Incompatible protocol",
  设备连接繁忙: "Device connection is busy",
});
export const chinese: Record<string, string> = {
  "Connecting to your workspace…": "正在连接工作台…",
  "YOUR MACHINES. ONE WORKSPACE.": "你的设备，同一个工作台",
  "A personal command center for your work.": "为你而设的个人开发工作台。",
  "WELCOME BACK": "欢迎回来",
  "Self-hosted · Your infrastructure": "自主部署 · 数据由你掌控",
  "Personal workspace": "个人工作台",
  "Personal account": "个人账号",
  MACHINES: "设备",
  Workspace: "工作台",
  Overview: "概览",
  "REMOTE TERMINAL": "远程终端",
  OFFLINE: "离线",
  ONLINE: "在线",
  "YOUR PERSONAL COMMAND CENTER": "你的个人开发工作台",
  "CONNECTED MACHINES": "已连接设备",
  "RUNNING TERMINALS": "运行中的终端",
};
