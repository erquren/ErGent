import { expect, test, type Locator, type Page } from "@playwright/test";
import { mkdirSync, readFileSync } from "node:fs";
import { dirname, resolve, sep } from "node:path";
import type { ChatEvent, ChatSummary } from "../../apps/web/src/chats";

async function mockChatWorkspace(
  page: Page,
  title = "",
  secondMachine = false,
) {
  const origin = "http://chat.ergent.test";
  const dist = resolve("apps/web/dist");
  const machine = {
    id: "mini",
    name: "Mac mini",
    os: "macos",
    arch: "aarch64",
    online: true,
    revoked: false,
    defaultCwd: "/Users/dev/projects/ErGent",
  };
  const chat: ChatSummary = {
    id: "chat-1",
    machineId: machine.id,
    cwd: machine.defaultCwd,
    title,
    status: "idle",
    canSend: true,
    advanced: true,
    permissionMode: "default",
    permissionControls: true,
  };
  const events: ChatEvent[] = [];
  const sent: {
    text: string;
    images: string[];
    requestId: string;
    files?: { name: string; mime: string; data: string }[];
  }[] = [];
  const receivedActions: { path: string; body: unknown }[] = [];
  const api = {
    legacyModels: false,
    creates: [] as Record<string, unknown>[],
    modelTools: [] as string[],
    lastSettings: {} as Record<string, unknown>,
    steerText: "",
  };
  const icon = readFileSync(resolve(dist, "icon-192.png"));
  const imagePath = "/api/v1/chats/chat-1/images/logo";
  await page.routeWebSocket("**/api/v1/ws/browser", (socket) => {
    socket.send(
      JSON.stringify({
        type: "inventory.chunk",
        payload: {
          transferId: "1",
          index: 0,
          last: true,
          dataBase64: Buffer.from(
            JSON.stringify({
              type: "inventory.sync",
              payload: {
                machines: secondMachine
                  ? [
                      machine,
                      {
                        ...machine,
                        id: "laptop",
                        name: "Work laptop",
                        defaultCwd: "/work",
                      },
                    ]
                  : [machine],
                sessions: [],
              },
            }),
          ).toString("base64"),
        },
      }),
    );
  });
  await page.route(origin + "/**", async (route) => {
    const url = new URL(route.request().url());
    const path = secondMachine
      ? url.pathname.replace("/machines/laptop/", "/machines/mini/")
      : url.pathname;
    const send = (data: unknown) => route.fulfill({ json: { data } });
    if (path.endsWith("/auth/setup")) return send({ required: false });
    if (path.endsWith("/auth/csrf")) return send({ csrfToken: "test" });
    if (path.endsWith("/auth/me")) return send({ username: "tester" });
    if (path === imagePath)
      return route.fulfill({ body: icon, contentType: "image/png" });
    if (path === "/api/v1/machines/mini/chat-models")
      api.modelTools.push(url.searchParams.get("provider") ?? "codex");
    if (path === "/api/v1/machines/mini/chat-models" && api.legacyModels)
      return send({
        advanced: true,
        models: [{ id: "gpt-5.4", displayName: "Gpt-5.4" }],
      });
    if (path === "/api/v1/machines/mini/chat-permissions") {
      const tool = url.searchParams.get("provider");
      expect(url.searchParams.get("cwd")).toBeTruthy();
      if (tool === "claude")
        return send({
          currentMode: null,
          modes: [{ id: "plan", label: "Plan only" }],
        });
      if (tool === "antigravity")
        return send({
          currentMode: "default",
          modes: [
            { id: "default", label: "Standard" },
            { id: "accept-edits", label: "Accept edits" },
          ],
        });
      return send({
        currentMode: "onRequest",
        modes: [
          { id: "default", label: "Device default" },
          { id: "onRequest", label: "按需审批" },
          { id: "alwaysAllow", label: "Always allow in workspace" },
          { id: "fullAccess", label: "Full access" },
        ],
      });
    }
    if (path === "/api/v1/machines/mini/chat-models")
      return send({
        advanced: true,
        inferenceControls: true,
        defaults: {
          model: "gpt-5.4",
          reasoningEffort: "medium",
          sandbox: "workspaceWrite",
          approvalPolicy: "on-request",
          serviceTier:
            url.pathname.includes("/mini/") && !url.searchParams.has("provider")
              ? "priority"
              : "default",
        },
        models: [
          {
            id: "gpt-5.4",
            displayName: "Gpt-5.4",
            isDefault: true,
            supportedReasoningEfforts: ["low", "medium", "high", "xhigh"],
            defaultReasoningEffort: "medium",
            supportsFast: true,
          },
          {
            id: "other-model",
            displayName: "Other model",
            supportedReasoningEfforts: ["low", "ultra"],
            supportsFast: false,
          },
        ],
      });
    if (path === "/api/v1/machines/mini/chats") {
      if (route.request().method() === "GET")
        return send({
          providers: ["codex", "ercode", "antigravity", "claude"],
          codexLibrary: chat.cliCommands === true,
          permissionControls: chat.permissionControls,
          items:
            chat.title &&
            url.pathname.includes("/mini/") &&
            !!chat.archived === url.searchParams.has("archived")
              ? [chat]
              : [],
        });
      if (route.request().method() === "POST") {
        const body = route.request().postDataJSON();
        api.creates.push(body);
        Object.assign(chat, body);
        return send(chat);
      }
    }
    if (
      path === "/api/v1/chats/chat-1" &&
      route.request().method() === "PATCH"
    ) {
      api.lastSettings = route.request().postDataJSON();
      Object.assign(chat, api.lastSettings);
      return send(chat);
    }
    if (path === "/api/v1/chats/chat-1")
      return send({
        chat,
        events: events.filter(
          (e) => e.id > Number(url.searchParams.get("after")),
        ),
        hasMore: false,
      });
    if (path === "/api/v1/chats/chat-1/turn") {
      const body = route.request().postDataJSON();
      sent.push(body);
      const push = (event: Omit<ChatEvent, "id">) =>
        events.push({ ...event, id: events.length + 1 });
      push({
        kind: "user",
        text: body.text,
        images: [imagePath],
        files: (body.files ?? []).map(
          (f: { name: string; mime: string; data: string }) => ({
            name: f.name,
            mime: f.mime,
            size: Buffer.from(f.data, "base64").length,
            url: "/api/v1/chats/chat-1/files/design",
          }),
        ),
      });
      if (sent.length === 1) {
        push({ kind: "assistant_delta", text: "图标使用了青色终端符号，" });
        push({ kind: "assistant_delta", text: "在深色背景上轮廓清晰。" });
        push({
          kind: "assistant_delta",
          text: "\n~~~css\n.preview { background: #101827; padding: 12px; }\n~~~",
        });
        push({ kind: "completed", text: "" });
      } else {
        chat.status = "approval";
        chat.canSend = false;
        chat.approval = { requestId: "approval-1", text: "运行 npm test" };
      }
      return send({ accepted: true });
    }
    if (path.endsWith("/steer")) {
      const input = route.request().postDataJSON();
      expect(input.expectedTurnId).toBe("turn-two");
      api.steerText = input.text;
      chat.status = "question";
      chat.question = {
        requestId: "q",
        questions: [
          {
            id: "background",
            header: "背景",
            question: "想用哪种背景测试图标？",
            isOther: true,
            isSecret: false,
            options: [
              { label: "深色背景", description: "使用现有深色主题" },
              { label: "浅色背景", description: "使用浅色界面" },
            ],
          },
          {
            id: "name",
            header: "标题",
            question: "预览标题是什么？",
            isOther: false,
            isSecret: false,
            options: null,
          },
        ],
      };
      return send({ accepted: true });
    }
    if (path.endsWith("/answer")) {
      expect(route.request().postDataJSON()).toEqual({
        requestId: "q",
        answers: { background: ["深色背景"], name: ["对比预览"] },
      });
      chat.question = null;
      chat.status = "running";
      return send({ accepted: true });
    }
    if (path.endsWith("/approval") || path.endsWith("/interrupt")) {
      receivedActions.push({ path, body: route.request().postDataJSON() });
      chat.approval = null;
      chat.status = path.endsWith("/approval") ? "running" : "interrupted";
      chat.activeTurnId = chat.status === "running" ? "turn-two" : null;
      chat.canSend = chat.status === "interrupted";
      return send({ accepted: true });
    }
    if (path.startsWith("/api/")) return route.fulfill({ status: 404 });
    const asset = resolve(dist, path === "/" ? "index.html" : "." + path);
    if (!asset.startsWith(dist + sep)) return route.fulfill({ status: 404 });
    return route.fulfill({ path: asset });
  });

  return { origin, chat, sent, receivedActions, icon, events, api };
}

function choice(panel: Locator, group: string, name: string | RegExp) {
  return panel
    .getByRole("group", { name: group, exact: true })
    .getByRole("button", { name, exact: true });
}

test("ErCode uses its own model catalog and keeps the selected model on create", async ({
  page,
}) => {
  const { origin, chat, api } = await mockChatWorkspace(page);
  await page.goto(origin);
  await page
    .locator(".overview")
    .getByRole("button", { name: "新建会话" })
    .click();
  const dialog = page.getByRole("dialog", { name: "新建会话" });
  await dialog.getByRole("button", { name: "会话位置" }).click();
  await dialog.getByLabel("会话工具").selectOption("ercode");
  await dialog.getByRole("button", { name: "模型与思考强度" }).click();
  const models = page.getByRole("dialog", {
    name: "模型与思考强度",
    exact: true,
  });
  await choice(models, "模型", /other model/i).click();
  await models.getByRole("button", { name: "完成" }).click();
  await dialog.getByRole("button", { name: "执行权限" }).click();
  const permissions = page.getByRole("dialog", {
    name: "执行权限",
    exact: true,
  });
  await expect(
    permissions.getByText("此目录的设备默认权限：按需审批"),
  ).toBeVisible();
  await choice(permissions, "执行权限", /完全访问/).click();
  await expect(permissions).toBeHidden();
  await dialog.getByRole("button", { name: "创建会话" }).click();
  await expect(page.getByText("和 ErCode 开始对话")).toBeVisible();
  expect(chat.provider).toBe("ercode");
  expect(api.modelTools).toContain("ercode");
  expect(chat.model).toBe("other-model");
  expect(chat.permissionMode).toBe("fullAccess");
  const composer = page.locator(".chat-composer");
  await expect(
    composer.getByRole("button", { name: "执行权限" }),
  ).toContainText("完全访问");
  await expect(
    composer.getByRole("button", { name: "模型与思考强度" }),
  ).toContainText(/other[ -]model/i);
});

test("a new draft sends its first attachment and reuses the last choices for the same device and tool", async ({
  page,
}) => {
  const { origin, chat, icon, sent, api } = await mockChatWorkspace(
    page,
    "",
    true,
  );
  chat.status = "creating";
  chat.canSend = false;
  await page.goto(origin);
  await page
    .locator(".overview")
    .getByRole("button", { name: "新建会话" })
    .first()
    .click();
  const draft = page.getByRole("dialog", { name: "新建会话" });
  const location = draft.getByRole("button", { name: "会话位置" });
  const model = draft.getByRole("button", { name: "模型与思考强度" });
  const permission = draft.getByRole("button", { name: "执行权限" });
  await expect(draft.getByRole("combobox")).toHaveCount(0);
  await expect(model).toContainText(/gpt-5\.4/i);
  await expect(model).toContainText("中");
  await expect(permission).toContainText("按需审批");
  await expect(model.getByRole("img", { name: "Fast" })).toBeVisible();
  await model.click();
  const models = page.getByRole("dialog", {
    name: "模型与思考强度",
    exact: true,
  });
  await choice(models, "模型", /gpt-5\.4/i).click();
  await choice(models, "思考强度", "极高").click();
  await choice(models, "响应速度", "Fast").click();
  await models.getByRole("button", { name: "完成" }).click();
  await permission.click();
  await choice(
    page.getByRole("dialog", { name: "执行权限", exact: true }),
    "执行权限",
    /完全访问/,
  ).click();
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    draft.getByRole("button", { name: "添加文件" }).click(),
  ]);
  await chooser.setFiles({
    name: "draft.png",
    mimeType: "image/png",
    buffer: icon,
  });
  await expect(draft.getByRole("img", { name: "draft.png" })).toBeVisible();
  await draft
    .getByRole("textbox", { name: "消息", exact: true })
    .fill("Describe the attached icon");
  await draft.getByRole("button", { name: "发送消息" }).click();
  await expect(
    page
      .locator(".chat-composer")
      .getByRole("textbox", { name: "消息", exact: true }),
  ).toHaveValue("Describe the attached icon");
  expect(sent).toHaveLength(0);
  chat.status = "idle";
  chat.canSend = true;
  await expect.poll(() => sent.length).toBe(1);
  expect(sent[0].text).toBe("Describe the attached icon");
  expect(sent[0].images).toEqual([
    "data:image/png;base64," + icon.toString("base64"),
  ]);
  expect(api.creates).toHaveLength(1);
  await page.reload();
  await page.getByRole("button", { name: "在 Mac mini 新建会话" }).click();
  await expect(draft).toBeVisible();
  await expect(model).toContainText("极高");
  await expect(model.getByRole("img", { name: "Fast" })).toBeVisible();
  await expect(permission).toContainText("完全访问");
  await location.click();
  const provider = draft.getByLabel("会话工具");
  await provider.selectOption("ercode");
  await expect(model.getByRole("img", { name: "Fast" })).toHaveCount(0);
  await expect(permission).not.toContainText("完全访问");
  await provider.selectOption("codex");
  await expect(permission).toContainText("完全访问");
  const device = draft.getByRole("combobox", { name: "设备", exact: true });
  await device.selectOption("laptop");
  await expect(model.getByRole("img", { name: "Fast" })).toHaveCount(0);
  await expect(permission).not.toContainText("完全访问");
  await device.selectOption("mini");
  await expect(permission).toContainText("完全访问");
  await draft.getByRole("button", { name: "创建会话" }).click();
  await expect.poll(() => api.creates.length).toBe(2);
  expect(api.creates[1]).toMatchObject({
    model: "gpt-5.4",
    reasoningEffort: "xhigh",
    serviceTier: "fast",
    permissionMode: "fullAccess",
  });
  expect(sent).toHaveLength(1);
});

test("a rejected first turn remains editable when returning to the chat and retries once with the same request ID", async ({
  page,
}) => {
  const { origin, chat, sent } = await mockChatWorkspace(page);
  const other = { ...chat, id: "chat-2", title: "Another chat" };
  await page.route("**/machines/mini/chats*", (route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({
      json: {
        data: {
          permissionControls: true,
          items: chat.title ? [other, chat] : [other],
        },
      },
    });
  });
  await page.route("**/chats/chat-2?*", (route) =>
    route.fulfill({
      json: { data: { chat: other, events: [], hasMore: false } },
    }),
  );
  let attempts = 0;
  let firstId = "";
  await page.route("**/chats/chat-1/turn", (route) => {
    if (++attempts > 1) return route.fallback();
    firstId = route.request().postDataJSON().requestId;
    return route.fulfill({
      status: 503,
      json: { error: { message: "Turn temporarily unavailable" } },
    });
  });
  await page.goto(origin);
  await page
    .locator(".overview")
    .getByRole("button", { name: "新建会话" })
    .click();
  const draft = page.getByRole("dialog", { name: "新建会话" });
  await draft
    .getByRole("textbox", { name: "消息" })
    .fill("Try this first message");
  await draft.getByRole("button", { name: "发送消息" }).click();
  await expect(page.getByRole("alert")).toHaveText(
    "Turn temporarily unavailable",
  );
  await page.locator(".session-card").filter({ hasText: other.title }).click();
  await expect(page.locator(".chat-page h1")).toHaveText(other.title);
  await page.locator(".session-card").filter({ hasText: chat.title }).click();
  const input = page
    .locator(".chat-composer")
    .getByRole("textbox", { name: "消息" });
  await expect(input).toHaveValue("Try this first message");
  const send = page
    .locator(".chat-composer")
    .getByRole("button", { name: "发送消息" });
  await expect(send).toBeEnabled();
  expect(attempts).toBe(1);
  await send.click();
  await expect.poll(() => sent.length).toBe(1);
  expect(sent[0].requestId).toBe(firstId);
  expect(attempts).toBe(2);
});

for (const [provider, name] of [
  ["antigravity", "Google Antigravity"],
  ["claude", "Claude Code"],
]) {
  test(`creates and reopens a ${name} conversation`, async ({ page }) => {
    const { origin, chat } = await mockChatWorkspace(page);
    await page.goto(origin);
    await page
      .locator(".overview")
      .getByRole("button", { name: "新建会话" })
      .click();
    const dialog = page.getByRole("dialog", { name: "新建会话" });
    await dialog.getByRole("button", { name: "会话位置" }).click();
    await dialog.getByLabel("会话工具").selectOption(provider);
    await expect(dialog.getByLabel("会话名称")).toHaveValue(name + " 1");
    await expect(
      dialog.getByRole("button", { name: "模型与思考强度" }),
    ).toHaveCount(0);
    await dialog.getByRole("button", { name: "执行权限" }).click();
    const permissions = page.getByRole("dialog", {
      name: "执行权限",
      exact: true,
    });
    const mode = provider === "claude" ? "plan" : "accept-edits";
    const modeName =
      provider === "claude" ? "Plan only" : /^(Accept edits|自动接受编辑)$/i;
    await expect(
      permissions.getByText(
        provider === "claude"
          ? "此工具未报告此目录的默认权限。"
          : "此目录的设备默认权限：标准",
      ),
    ).toBeVisible();
    await choice(permissions, "执行权限", modeName).click();
    await expect(permissions).toBeHidden();
    await dialog.getByRole("button", { name: "创建会话" }).click();
    await expect(page.getByText(`和 ${name} 开始对话`)).toBeVisible();
    expect(chat.provider).toBe(provider);
    expect(chat.providerMode).toBe(mode);
    await page.getByLabel("消息", { exact: true }).fill("hello");
    await page.getByRole("button", { name: "发送消息" }).click();
    await expect(page.locator(".from-agent .chat-author")).toHaveText(name);
    await page.reload();
    await page
      .locator(".session-card")
      .filter({ hasText: name + " 1" })
      .click();
    await expect(page.locator(".from-agent .chat-author")).toHaveText(name);
    await page.getByRole("button", { name: "执行权限" }).click();
    await expect(choice(permissions, "执行权限", modeName)).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await choice(permissions, "执行权限", "设备默认").click();
    await expect(permissions).toBeHidden();
    expect(chat.providerMode).toBeNull();
  });
}

test("assistant replies render Markdown from history and across streamed chunks", async ({
  page,
}) => {
  const { origin, events } = await mockChatWorkspace(page, "格式化回复");
  const code = "  const message = '" + "abc".repeat(40) + "';";
  events.push(
    { id: 1, kind: "assistant_message", text: "## 上轮总结" },
    { id: 2, kind: "user", text: "**请给出步骤**" },
    {
      id: 3,
      kind: "assistant_delta",
      text:
        "### 操作步骤\n\n1. **构建**\n   - 运行 `pnpm build`\n\n~~~js\n" +
        code.slice(0, 12),
    },
  );
  await page.setViewportSize({ width: 360, height: 780 });
  await page.addInitScript(() =>
    sessionStorage.setItem("ergent.currentChat.tester", "chat/chat-1"),
  );
  await page.goto(origin);
  await expect(page.getByRole("heading", { name: "上轮总结" })).toBeVisible();
  await expect(page.locator(".from-user p")).toHaveText("**请给出步骤**");
  const reply = page.locator(".from-agent").last();
  await expect(reply.locator("pre code")).toHaveText(code.slice(0, 12));
  events.push({
    id: 4,
    kind: "assistant_delta",
    text: [
      code.slice(12),
      "~~~",
      "",
      "> 先阅读[说明](https://example.com/docs)。",
      "",
      "| 项目 | 结果 | 备注 |",
      "| --- | --- | --- |",
      "| 构建与发布前的准备工作 | 所有检查均已通过 | 已验证桌面与手机端的显示效果 |",
      "",
      "第一行",
      "第二行",
      "",
      "<b>原样显示</b> [无效链接](javascript:void(0))",
    ].join("\n"),
  });
  await expect(reply.getByRole("table")).toBeVisible();
  await expect(
    reply.getByRole("heading", { name: "操作步骤", level: 3 }),
  ).toBeVisible();
  await expect(reply.locator("ol strong")).toHaveText("构建");
  await expect(reply.locator("ol ul code")).toHaveText("pnpm build");
  await expect(reply.locator("blockquote a")).toHaveAttribute(
    "href",
    "https://example.com/docs",
  );
  await expect(reply.getByRole("columnheader", { name: "结果" })).toBeVisible();
  await expect(
    reply.locator("p", { hasText: "第一行" }).locator("br"),
  ).toHaveCount(1);
  await expect(reply).toContainText("<b>原样显示</b>");
  await expect(reply.getByRole("link", { name: "无效链接" })).toHaveCount(0);
  await expect(reply.locator("pre code")).toHaveJSProperty("textContent", code);
  for (const selector of ["pre", ".chat-table"]) {
    expect(
      await reply
        .locator(selector)
        .evaluate((el) => el.scrollWidth > el.clientWidth),
    ).toBe(true);
  }
  expect(
    await page
      .locator(".chat-log")
      .evaluate((el) => el.scrollWidth <= el.clientWidth),
  ).toBe(true);
  await page.evaluate(() =>
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: (value: string) => sessionStorage.setItem("copied", value),
      },
    }),
  );
  await reply.getByRole("button", { name: "复制代码" }).click();
  await expect(reply.getByRole("button", { name: "已复制" })).toBeVisible();
  expect(await page.evaluate(() => sessionStorage.getItem("copied"))).toBe(
    code,
  );
  await page.reload();
  await expect(reply.locator("pre code")).toHaveJSProperty("textContent", code);
  await expect(reply.getByRole("table")).toBeVisible();
});

test("mobile chat sends photos, reads replies and returns to the same conversation", async ({
  page,
}) => {
  const { origin, chat, sent, receivedActions, icon, api } =
    await mockChatWorkspace(page);
  await page.setViewportSize({ width: 390, height: 780 });
  await page.goto(origin);
  const overview = page.locator(".overview");
  await expect(
    overview.getByRole("button", { name: "新建终端" }),
  ).toBeVisible();
  await overview.getByRole("button", { name: "新建会话" }).click();
  const dialog = page.getByRole("dialog", { name: "新建会话" });
  await dialog.getByRole("button", { name: "会话位置" }).click();
  await dialog.getByLabel("会话名称").fill("图标适配");
  await dialog.getByRole("button", { name: "模型与思考强度" }).click();
  const settings = page.getByRole("dialog", {
    name: "模型与思考强度",
    exact: true,
  });
  const effort = settings.getByRole("group", { name: "思考强度" });
  const speed = settings.getByRole("group", { name: "响应速度" });
  await choice(settings, "思考强度", "极高").click();
  await choice(settings, "响应速度", "Fast").click();
  await choice(settings, "模型", /other model/i).click();
  await expect(choice(settings, "思考强度", "设备默认")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(effort.getByRole("button")).toHaveText([
    "设备默认",
    "低",
    "超高",
  ]);
  await expect(speed.getByRole("button")).toHaveText(["设备默认", "标准"]);
  await expect(choice(settings, "响应速度", "设备默认")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await choice(settings, "响应速度", "标准").click();
  await choice(settings, "模型", /gpt-5\.4/i).click();
  await expect(choice(settings, "响应速度", "标准")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(effort.getByRole("button")).toHaveText([
    "设备默认",
    "低",
    "中",
    "高",
    "极高",
  ]);
  await choice(settings, "思考强度", "极高").click();
  await choice(settings, "响应速度", "Fast").click();
  await settings.getByRole("button", { name: "完成" }).click();
  await dialog.getByRole("button", { name: "执行权限" }).click();
  const permissionPanel = page.getByRole("dialog", {
    name: "执行权限",
    exact: true,
  });
  await choice(permissionPanel, "执行权限", "工作区内总是允许").click();
  await expect(permissionPanel).toBeHidden();
  await dialog.getByRole("button", { name: "创建会话" }).click();
  const composer = page.locator(".chat-composer");
  await expect(composer).toBeVisible();
  await expect(
    composer.getByRole("button", { name: "模型与思考强度" }),
  ).toContainText(/gpt-5\.4/i);
  await expect(
    composer.getByRole("button", { name: "模型与思考强度" }),
  ).toContainText("极高");
  await expect(composer.getByRole("img", { name: "Fast" })).toBeVisible();
  await expect(
    composer.getByRole("button", { name: "执行权限" }),
  ).toContainText("工作区内总是允许");
  expect(chat.reasoningEffort).toBe("xhigh");
  expect(chat.serviceTier).toBe("fast");
  await expect(page.locator(".terminal-canvas")).toHaveCount(0);
  const attachment = composer.getByRole("button", { name: "添加文件" });
  const permissions = composer.getByRole("button", { name: "执行权限" });
  const model = composer.getByRole("button", { name: "模型与思考强度" });
  const send = composer.getByRole("button", { name: "发送消息" });
  const boxes = await Promise.all(
    [attachment, permissions, model, send].map((button) =>
      button.boundingBox(),
    ),
  );
  for (let n = 1; n < boxes.length; n++) {
    const previous = boxes[n - 1]!;
    const current = boxes[n]!;
    expect(previous.x + previous.width).toBeLessThanOrEqual(current.x + 1);
    expect(
      Math.abs(
        previous.y + previous.height / 2 - current.y - current.height / 2,
      ),
    ).toBeLessThan(5);
  }
  const picker = composer.locator("input[type=file]");
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    attachment.click(),
  ]);
  await chooser.setFiles({
    name: "phone.heic",
    mimeType: "image/heic",
    buffer: Buffer.from("undecodable"),
  });
  await expect(page.getByRole("alert")).toHaveText(/请转换为 JPEG/);
  const file = { name: "ergent.png", mimeType: "image/png", buffer: icon };
  await picker.setInputFiles(file);
  const pdf = Buffer.from("%PDF-1.4 test attachment");
  const drop = await page.evaluateHandle((bytes) => {
    const transfer = new DataTransfer();
    transfer.items.add(
      new File([new Uint8Array(bytes)], "设计规范.pdf", {
        type: "application/pdf",
      }),
    );
    return transfer;
  }, Array.from(pdf));
  await composer.dispatchEvent("dragover", { dataTransfer: drop });
  await expect(composer).toHaveClass(/chat-file-target/);
  await composer.dispatchEvent("drop", { dataTransfer: drop });
  await drop.dispose();
  await expect(
    composer.getByRole("button", { name: "移除文件 设计规范.pdf" }),
  ).toBeVisible();
  await expect(composer.getByRole("img", { name: "ergent.png" })).toBeVisible();
  await composer.getByRole("button", { name: "移除图片 ergent.png" }).click();
  await expect(
    composer.getByRole("button", { name: "发送消息" }),
  ).toBeEnabled();
  await picker.setInputFiles(file);
  await composer
    .getByLabel("消息", { exact: true })
    .fill("这个图标在深色背景下清楚吗？");
  await composer.getByRole("button", { name: "发送消息" }).click();
  await expect(page.locator(".chat-message.from-agent p")).toHaveText(
    "图标使用了青色终端符号，在深色背景上轮廓清晰。",
  );
  await expect(page.getByAltText("附图 1")).toBeVisible();
  await expect(
    page.getByRole("link", { name: "设计规范.pdf" }),
  ).toHaveAttribute("download", "设计规范.pdf");
  expect(sent[0].files).toEqual([
    {
      name: "设计规范.pdf",
      mime: "application/pdf",
      data: pdf.toString("base64"),
    },
  ]);
  await expect(page.locator(".chat-message pre code")).toHaveText(
    ".preview { background: #101827; padding: 12px; }",
  );
  expect(sent[0].images).toEqual([
    "data:image/png;base64," + icon.toString("base64"),
  ]);
  expect(sent[0].requestId).toMatch(/^[a-f0-9-]{36}$/);
  await page.reload();
  await expect(page.locator(".chat-message.from-agent")).toBeVisible();
  await expect(page.getByRole("button", { name: "添加文件" })).toBeInViewport();
  await model.click();
  await expect(choice(settings, "思考强度", "极高")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(choice(settings, "响应速度", "Fast")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await choice(settings, "思考强度", "高").click();
  await expect.poll(() => chat.reasoningEffort).toBe("high");
  if (process.env.ERGENT_ADVANCED_SCREENSHOTS) {
    const folder = resolve(process.env.ERGENT_ADVANCED_SCREENSHOTS);
    mkdirSync(folder, { recursive: true });
    await settings.screenshot({
      path: resolve(folder, "model-inference-settings-zh.png"),
    });
  }
  await choice(settings, "思考强度", "设备默认").click();
  await choice(settings, "响应速度", "标准").click();
  await settings.getByRole("button", { name: "完成" }).click();
  await expect(composer.getByRole("img", { name: "Fast" })).toHaveCount(0);
  await permissions.click();
  await expect(
    choice(permissionPanel, "执行权限", "工作区内总是允许"),
  ).toHaveAttribute("aria-pressed", "true");
  await choice(permissionPanel, "执行权限", "按需审批").click();
  await expect(permissions).toContainText("按需审批");
  expect(chat.reasoningEffort).toBeNull();
  expect(chat.serviceTier).toBe("default");
  await model.click();
  await choice(settings, "响应速度", "设备默认").click();
  await settings.getByRole("button", { name: "完成" }).click();
  expect(chat.serviceTier).toBeNull();
  api.legacyModels = true;
  await page.reload();
  await model.click();
  await expect(
    settings.getByText("更新设备 Agent 后可选择思考强度和 Fast。"),
  ).toBeVisible();
  await expect(choice(settings, "响应速度", "Fast")).toHaveCount(0);
  await choice(settings, "模型", "设备默认").click();
  await settings.getByRole("button", { name: "完成" }).click();
  expect(api.lastSettings).not.toHaveProperty("reasoningEffort");
  expect(api.lastSettings).not.toHaveProperty("serviceTier");
  api.legacyModels = false;
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBeTruthy();
  if (process.env.ERGENT_CHAT_SCREENSHOT) {
    await page.emulateMedia({ colorScheme: "dark" });
    const path = resolve(process.env.ERGENT_CHAT_SCREENSHOT);
    mkdirSync(dirname(path), { recursive: true });
    await page.screenshot({ path });
  }
  await picker.setInputFiles({
    ...file,
    buffer: Buffer.concat([icon, Buffer.alloc(5 * 1024 * 1024)]),
  });
  await composer.getByRole("button", { name: "发送消息" }).click();
  await page.getByRole("button", { name: "允许本次操作" }).click();
  await composer.getByLabel("消息", { exact: true }).fill("也检查浅色主题");
  await composer.getByRole("button", { name: "追加到当前任务" }).click();
  await page.getByRole("radio", { name: /深色背景/ }).check();
  await page
    .getByRole("textbox", { name: "预览标题是什么？" })
    .fill("对比预览");
  const submitAnswer = page.getByRole("button", { name: "提交回答" });
  await page.setViewportSize({ width: 390, height: 395 });
  await expect(submitAnswer).toBeInViewport({ ratio: 1 });
  await page.setViewportSize({ width: 390, height: 780 });
  await expect(submitAnswer).toBeInViewport({ ratio: 1 });
  if (process.env.ERGENT_ADVANCED_SCREENSHOTS) {
    const folder = resolve(process.env.ERGENT_ADVANCED_SCREENSHOTS);
    await page.emulateMedia({ colorScheme: "dark" });
    mkdirSync(folder, { recursive: true });
    await page.screenshot({ path: resolve(folder, "advanced-mobile.png") });
    await page.setViewportSize({ width: 1240, height: 840 });
    await expect(submitAnswer).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: resolve(folder, "advanced-desktop.png") });
    await page.setViewportSize({ width: 390, height: 780 });
  }
  // A pending question is recoverable from the workspace, including after a refresh.
  chat.question!.questions[1].isSecret = true;
  await page.evaluate(() =>
    sessionStorage.removeItem("ergent.currentChat.tester"),
  );
  await page.reload();
  await page
    .locator(".tool-notifications")
    .getByRole("button", { name: /等待回答/ })
    .click();
  await page.getByRole("radio", { name: "其他答案" }).check();
  await expect(
    page.getByLabel("想用哪种背景测试图标？", { exact: true }),
  ).toBeVisible();
  await page.getByRole("radio", { name: /深色背景/ }).check();
  const secret = page.getByLabel("预览标题是什么？", { exact: true });
  await expect(secret).toHaveAttribute("type", "password");
  await expect(secret).toHaveValue("");
  await secret.fill("对比预览");
  await page.getByRole("button", { name: "提交回答" }).click();
  await page.getByRole("button", { name: "停止生成" }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "已中断" }),
  ).toBeVisible();
  expect(sent[1].text).toBe("");
  expect(sent[1].images[0]).toMatch(/^data:image\/jpeg;base64,/);
  expect(receivedActions).toEqual([
    {
      path: "/api/v1/chats/chat-1/approval",
      body: { requestId: "approval-1", allow: true },
    },
    { path: "/api/v1/chats/chat-1/interrupt", body: {} },
  ]);
  expect(api.steerText).toBe("也检查浅色主题");
  await page.setViewportSize({ width: 1240, height: 840 });
  const sections = page.getByRole("group", { name: "工作区栏目" });
  await sections.getByRole("button", { name: "终端", exact: true }).click();
  await expect(page.locator(".machine-list .session-card")).toHaveCount(0);
  await sections.getByRole("button", { name: "会话", exact: true }).click();
  await page.getByRole("button", { name: "会话管理", exact: true }).click();
  const manager = page.getByRole("dialog", { name: "会话管理" });
  await manager.getByRole("button", { name: "重命名 图标适配" }).click();
  await manager.getByLabel("会话名称").fill("设计会话");
  await manager.getByRole("button", { name: "保存名称" }).click();
  await manager.getByRole("button", { name: "归档 设计会话" }).click();
  await manager.getByRole("button", { name: "已归档", exact: true }).click();
  await manager.getByRole("button", { name: "恢复 设计会话" }).click();
  await manager.getByRole("button", { name: "当前会话", exact: true }).click();
  await expect(
    manager.getByRole("button", { name: "设计会话", exact: true }),
  ).toBeVisible();
});

test("older agents can restore an existing full-access chat to device defaults", async ({
  page,
}) => {
  const { origin, chat } = await mockChatWorkspace(page, "Existing chat");
  Object.assign(chat, {
    permissionControls: false,
    permissionMode: "fullAccess",
  });
  await page.addInitScript(() =>
    sessionStorage.setItem("ergent.currentChat.tester", "chat/chat-1"),
  );
  await page.goto(origin);
  const trigger = page.getByRole("button", { name: "执行权限" });
  await expect(trigger).toContainText("完全访问");
  await trigger.click();
  const settings = page.getByRole("dialog", { name: "执行权限", exact: true });
  const fullAccess = choice(settings, "执行权限", /完全访问/);
  await expect(fullAccess).toBeDisabled();
  await expect(fullAccess).toHaveAttribute("aria-pressed", "true");
  await choice(settings, "执行权限", "设备默认").click();
  await expect(settings).toBeHidden();
  await trigger.click();
  await expect(fullAccess).toHaveCount(0);
  expect(chat.permissionMode).toBe("default");
});

test("Codex permissions follow the device even if the model catalog fails", async ({
  page,
}) => {
  const { origin } = await mockChatWorkspace(page);
  await page.route("**/chat-models?*", (route) =>
    route.fulfill({
      status: 503,
      json: { error: { message: "Model lookup failed" } },
    }),
  );
  await page.goto(origin);
  await page
    .locator(".overview")
    .getByRole("button", { name: "新建会话" })
    .click();
  const dialog = page.getByRole("dialog", { name: "新建会话" });
  await dialog.getByRole("button", { name: "模型与思考强度" }).click();
  const models = page.getByRole("dialog", {
    name: "模型与思考强度",
    exact: true,
  });
  await expect(models.getByText("Model lookup failed")).toBeVisible();
  await models.getByRole("button", { name: "完成" }).click();
  const trigger = dialog.getByRole("button", { name: "执行权限" });
  await trigger.click();
  const permissions = page.getByRole("dialog", {
    name: "执行权限",
    exact: true,
  });
  await expect(
    permissions.getByText("此目录的设备默认权限：按需审批"),
  ).toBeVisible();
  await choice(permissions, "执行权限", /完全访问/).click();
  await expect(permissions).toBeHidden();
  await page.route("**/chat-permissions?*", (route) =>
    route.fulfill({
      json: {
        data: {
          currentMode: "onRequest",
          modes: [
            { id: "default", label: "Device default" },
            { id: "onRequest", label: "按需审批" },
          ],
        },
      },
    }),
  );
  await dialog.getByRole("button", { name: "会话位置" }).click();
  await dialog.getByLabel("工作目录").fill("/Users/dev/projects/restricted");
  await trigger.click();
  await expect(
    permissions.getByText("此目录的设备默认权限：按需审批"),
  ).toBeVisible();
  await expect(choice(permissions, "执行权限", /完全访问/)).toHaveCount(0);
  await expect(choice(permissions, "执行权限", "工作区内总是允许")).toHaveCount(
    0,
  );
  await expect(choice(permissions, "执行权限", "设备默认")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
});

async function composeTwoLinesWithIme(page: Page, input: Locator) {
  await expect(input).toHaveAttribute("enterkeyhint", "send");
  await input.fill("你好");
  await input.dispatchEvent("compositionstart", { data: "你好" });
  await input.dispatchEvent("keydown", {
    key: "Enter",
    code: "Enter",
    isComposing: true,
    keyCode: 229,
  });
  await input.dispatchEvent("compositionend", { data: "你好" });
  await input.dispatchEvent("keydown", {
    key: "Enter",
    code: "Enter",
    repeat: true,
  });
  await expect(input).toHaveValue("你好");
  await input.press("Shift+Enter");
  await expect(input).toHaveValue("你好\n");
  await page.keyboard.insertText("第二行");
}

for (const hasTouch of [false, true]) {
  test.describe(hasTouch ? "touch Enter key" : "desktop Enter key", () => {
    test.use({
      hasTouch,
      viewport: hasTouch
        ? { width: 390, height: 780 }
        : { width: 1280, height: 800 },
    });
    test("Enter sends from a draft and an existing chat, Shift+Enter inserts a line, and IME confirmation preserves the draft", async ({
      page,
    }) => {
      const { origin, sent, api } = await mockChatWorkspace(page);
      await page.goto(origin);
      await page
        .locator(".overview")
        .getByRole("button", { name: "新建会话" })
        .click();
      const draft = page.getByRole("dialog", { name: "新建会话" });
      const input = draft.getByRole("textbox", { name: "消息", exact: true });
      await composeTwoLinesWithIme(page, input);
      expect(api.creates).toHaveLength(0);
      expect(sent).toHaveLength(0);
      await input.press("Enter");
      await expect
        .poll(() => sent.map((body) => body.text))
        .toEqual(["你好\n第二行"]);
      await expect(draft).toBeHidden();
      const chat = page.locator(".chat-composer");
      const reply = chat.getByRole("textbox", { name: "消息", exact: true });
      await expect(reply).toHaveValue("");
      await composeTwoLinesWithIme(page, reply);
      expect(sent).toHaveLength(1);
      await expect(
        chat.getByRole("button", { name: "发送消息" }),
      ).toBeEnabled();
      await reply.press("Enter");
      await expect
        .poll(() => sent.map((body) => body.text))
        .toEqual(["你好\n第二行", "你好\n第二行"]);
      expect(api.creates).toHaveLength(1);
    });
  });
}

async function openChatForCommands(
  page: Page,
  provider: ChatSummary["provider"] = "codex",
) {
  const workspace = await mockChatWorkspace(page, "移动端会话设置");
  Object.assign(workspace.chat, {
    provider,
    cliCommands: true,
    cliActions: true,
    cliThreadId: "native-thread-123",
    contextTokens: 1200,
    contextWindow: 64000,
    cwd: "/Users/dev/projects/ErGent/mobile",
    model: "gpt-5.4",
    reasoningEffort: "high",
    serviceTier: "fast",
    permissionMode: "onRequest",
  });
  await page.route("**/chat-1/cli/usage", (route) =>
    route.fulfill({
      json: {
        data: {
          usage: [
            {
              limitName: "5h",
              primary: {
                usedPercent: 37,
                windowDurationMins: 300,
                resetsAt: null,
              },
              secondary: null,
            },
          ],
        },
      },
    }),
  );
  await page.route("**/chat-1/cli/mcp", (route) =>
    route.fulfill({
      json: {
        data: {
          mcp: [
            {
              name: "workspace-docs",
              runtimeStatus: "connected",
              authStatus: null,
              toolCount: 4,
            },
          ],
        },
      },
    }),
  );
  await page.route("**/chat-1/cli/commands", (route) =>
    route.fulfill({
      json: {
        data: {
          commands: [
            provider === "claude"
              ? { name: "/model", description: "Claude model information" }
              : { name: "/tools", description: "Show project tools" },
            {
              name: "/project:review",
              description: "Review a change",
              argumentHint: "<branch>",
            },
          ],
        },
      },
    }),
  );
  await page.route("**/chat-1/cli/picker", (route) =>
    route.fulfill({
      json: {
        data: {
          commands: [
            { name: "/native-only", description: "Open an interactive panel" },
          ],
        },
      },
    }),
  );
  workspace.events.push(
    { id: 1, kind: "user", text: "这个会话用的是什么模型？" },
    { id: 2, kind: "assistant_delta", text: "当前会话使用 GPT-5.4。" },
    { id: 3, kind: "completed", text: "" },
  );
  await page.addInitScript(() =>
    sessionStorage.setItem("ergent.currentChat.tester", "chat/chat-1"),
  );
  await page.goto(workspace.origin);
  const composer = page.locator(".chat-composer");
  const input = composer.getByLabel("消息", { exact: true });
  await expect(input).toBeVisible();
  return {
    ...workspace,
    input,
    menu: page.getByRole("listbox", { name: "斜杠命令" }),
    send: composer.getByRole("button", { name: "发送消息" }),
  };
}

test("slash commands filter, complete and run locally from the keyboard", async ({
  page,
}) => {
  const { input, menu, send, sent } = await openChatForCommands(page);
  await input.press("/");
  await expect(menu).toBeVisible();
  const selected = menu.getByRole("option", { selected: true });
  const first = await selected.textContent();
  await input.press("ArrowDown");
  await expect(selected).not.toHaveText(first!);
  await expect(input).toHaveAttribute(
    "aria-activedescendant",
    await selected.evaluate((option) => option.id),
  );
  await input.press("ArrowUp");
  await expect(selected).toHaveText(first!);
  await input.fill("/mo");
  await expect(menu.getByRole("option")).toHaveCount(1);
  await expect(selected).toContainText("/model");
  await input.press("Tab");
  await expect(input).toHaveValue("/model");
  await expect(input).toBeFocused();
  await input.dispatchEvent("compositionstart");
  await expect(menu).toBeHidden();
  await input.dispatchEvent("keydown", { key: "Enter", isComposing: true });
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(input).toHaveValue("/model");
  await input.dispatchEvent("compositionend");
  await input.press("Enter");
  const settings = page.getByRole("dialog", { name: "模型与思考强度" });
  await expect(choice(settings, "模型", /gpt-5\.4/i)).toBeFocused();
  await expect(input).toHaveValue("");
  await page.keyboard.press("Escape");
  await input.fill("/permissions");
  await page.getByRole("button", { name: "执行命令" }).click();
  const permissionPanel = page.getByRole("dialog", {
    name: "执行权限",
    exact: true,
  });
  await expect(choice(permissionPanel, "执行权限", "按需审批")).toBeFocused();
  await page.keyboard.press("Escape");
  await input.fill("/resume");
  await input.press("Enter");
  await expect(
    page.getByRole("dialog", { name: "本机 Codex 项目" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await input.fill("/model gpt-5.4");
  await input.press("Control+Enter");
  await expect(input).toHaveValue("/model gpt-5.4");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(
    page.getByText("请单独输入 /model，再在面板中选择。"),
  ).toBeVisible();
  await input.fill("/unknown");
  await expect(menu.getByRole("option")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "执行命令" })).toBeDisabled();
  await input.press("Enter");
  await expect(input).toHaveValue("/unknown");
  expect(sent).toHaveLength(0);
  await input.press("Escape");
  await expect(menu).toBeHidden();
  await expect(input).toHaveValue("/unknown");
  await send.click();
  await expect
    .poll(() => sent.map((request) => request.text))
    .toEqual(["/unknown"]);
});

test.describe("touch composer", () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 780 } });

  test("slash suggestions fit the mobile viewport and open the corresponding control", async ({
    page,
  }) => {
    const { input, menu, send, sent, api } = await openChatForCommands(page);
    await input.fill("/");
    const settings = page.getByRole("dialog", { name: "模型与思考强度" });
    const fast = menu.getByRole("option", { name: /\/fast\b/ });
    await expect(fast).toBeInViewport({ ratio: 1 });
    if (process.env.ERGENT_SLASH_SCREENSHOT) {
      const path = resolve(process.env.ERGENT_SLASH_SCREENSHOT);
      mkdirSync(dirname(path), { recursive: true });
      await page.screenshot({ path });
    }
    await page.setViewportSize({ width: 320, height: 385 });
    await expect(page.locator(".chat-slash-menu")).toBeInViewport({ ratio: 1 });
    await expect(input).toBeInViewport({ ratio: 1 });
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBe(320);
    await fast.tap();
    await expect(choice(settings, "响应速度", "Fast")).toBeFocused();
    await settings.getByRole("button", { name: "关闭弹窗" }).tap();
    await page.setViewportSize({ width: 390, height: 780 });
    await input.fill("/status");
    await menu.getByRole("option", { name: /\/status\b/ }).tap();
    const status = page.getByRole("dialog", { name: "会话状态" });
    await expect(status).toContainText(/gpt-5\.4/i);
    await expect(status).toContainText("Fast");
    await expect(status).toContainText("native-thread-123");
    await expect(status).toContainText("1,200 / 64,000 tokens");
    await expect(status).toContainText("37%");
    await page.keyboard.press("Escape");
    await input.fill("/new");
    await menu.getByRole("option", { name: /\/new\b/ }).tap();
    await expect
      .poll(() => api.creates[0])
      .toMatchObject({
        cwd: "/Users/dev/projects/ErGent/mobile",
        title: "Codex 1",
        model: "gpt-5.4",
      });
    await expect(page.getByRole("dialog")).toHaveCount(0);
    expect(sent).toHaveLength(0);
    await input.fill("/custom");
    await page.getByRole("button", { name: "关闭命令菜单" }).tap();
    await expect(menu).toBeHidden();
    await expect(input).toHaveValue("/custom");
    for (const text of ["检查 /model 的说明", "/tmp/logs/output.txt"]) {
      await input.fill(text);
      await expect(menu).toBeHidden();
      await send.tap();
      await expect.poll(() => sent.at(-1)?.text).toBe(text);
      await expect(input).toHaveValue("");
    }
  });
});

for (const provider of ["claude", "antigravity"] as const) {
  test(`${provider} uses its advertised commands and preserves native arguments`, async ({
    page,
  }) => {
    const { input, menu, sent } = await openChatForCommands(page, provider);
    await input.fill("/");
    await expect(menu.getByRole("option")).toHaveCount(3);
    await expect(
      menu.getByRole("option", { name: /native-only/ }),
    ).toBeVisible();
    await expect(menu.getByRole("option", { name: /\/resume/ })).toHaveCount(0);
    await menu
      .getByRole("option", {
        name: "/project:review Review a change · <branch>",
      })
      .click();
    await expect(input).toHaveValue("/project:review ");
    expect(sent).toHaveLength(0);
    await input.pressSequentially("release");
    await input.press("Enter");
    await expect
      .poll(() => sent.map((s) => s.text))
      .toEqual(["/project:review release"]);
    const command = provider === "claude" ? "/model" : "/tools";
    await input.fill(command.slice(0, 3));
    await menu.getByRole("option", { name: new RegExp(command) }).click();
    await expect.poll(() => sent.at(-1)?.text).toBe(command);
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });
}

test("ErCode displays its MCP data and resumes from the ErCode library", async ({
  page,
}) => {
  const { input, menu, sent } = await openChatForCommands(page, "ercode");
  await input.fill("/mcp");
  await menu.getByRole("option").click();
  await expect(
    page.getByRole("dialog", { name: "ErCode · MCP" }),
  ).toContainText("workspace-docs");
  await page.keyboard.press("Escape");
  await input.fill("/resume");
  await input.press("Enter");
  await expect(
    page.getByRole("dialog", { name: "本机 ErCode 项目" }),
  ).toBeVisible();
  expect(sent).toHaveLength(0);
});

test("Codex combines installed commands with chat actions without sending slash text to the model", async ({
  page,
}) => {
  const { input, menu, sent } = await openChatForCommands(page);
  await input.fill("/");
  for (const label of [
    "代码审查",
    "侧边",
    "分享聊天",
    "创建聊天分支",
    "初始化",
    "压缩",
    "反馈",
    "归档",
    "使用情况和计费",
  ]) {
    await expect(
      menu.getByRole("option", { name: new RegExp(label) }).first(),
    ).toBeAttached();
  }
  await input.fill("/project:");
  await expect(menu.getByRole("option")).toContainText("/project:review");
  await page.route("**/chat-1/native-cli", (route) =>
    route.fulfill({
      status: 409,
      json: { error: { message: "测试终端离线" } },
    }),
  );
  const opened = page.waitForRequest((req) =>
    req.url().endsWith("/native-cli"),
  );
  await input.press("Enter");
  expect((await opened).postDataJSON().draft).toBe("/project:review");
  await input.fill("/feedback");
  await input.press("Enter");
  await expect(page.getByRole("button", { name: "发送反馈" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await input.fill("/review");
  await input.press("Enter");
  await expect
    .poll(() => sent.at(-1))
    .toMatchObject({ action: "review", text: "/review" });
});
