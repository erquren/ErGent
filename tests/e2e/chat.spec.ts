import { expect, test, type Page } from "@playwright/test";
import { mkdirSync, readFileSync } from "node:fs";
import { dirname, resolve, sep } from "node:path";
import type { ChatEvent, ChatSummary } from "../../apps/web/src/chats";

async function mockChatWorkspace(page: Page, title = "") {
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
              payload: { machines: [machine], sessions: [] },
            }),
          ).toString("base64"),
        },
      }),
    );
  });
  await page.route(origin + "/**", async (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    const send = (data: unknown) => route.fulfill({ json: { data } });
    if (path.endsWith("/auth/setup")) return send({ required: false });
    if (path.endsWith("/auth/csrf")) return send({ csrfToken: "test" });
    if (path.endsWith("/auth/me")) return send({ username: "tester" });
    if (path === imagePath)
      return route.fulfill({ body: icon, contentType: "image/png" });
    if (path === "/api/v1/machines/mini/chat-models" && api.legacyModels)
      return send({
        advanced: true,
        models: [{ id: "gpt-5.4", displayName: "Gpt-5.4" }],
      });
    if (path === "/api/v1/machines/mini/chat-models")
      return send({
        advanced: true,
        inferenceControls: true,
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
          items:
            chat.title && !!chat.archived === url.searchParams.has("archived")
              ? [chat]
              : [],
        });
      if (route.request().method() === "POST") {
        Object.assign(chat, route.request().postDataJSON());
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
  await dialog.getByLabel("会话名称").fill("图标适配");
  const modelSelect = dialog.getByLabel("模型", { exact: true });
  const effort = dialog.getByLabel("思考强度");
  const speed = dialog.getByLabel("响应速度");
  await effort.selectOption({ label: "极高" });
  await speed.selectOption({ label: "Fast" });
  await modelSelect.selectOption("other-model");
  await expect(effort).toHaveValue("");
  await expect(effort.locator("option")).toHaveText(["设备默认", "低", "超高"]);
  await expect(speed.locator("option")).toHaveText(["设备默认", "标准"]);
  await expect(speed).toHaveValue("");
  await speed.selectOption("default");
  await expect(dialog.getByText("此模型未提供 Fast。")).toBeVisible();
  await modelSelect.selectOption({ label: "GPT-5.4" });
  await expect(modelSelect).toHaveValue("gpt-5.4");
  await expect(speed).toHaveValue("default");
  await expect(effort.locator("option")).toHaveText([
    "设备默认",
    "低",
    "中（模型默认）",
    "高",
    "极高",
  ]);
  await effort.selectOption({ label: "极高" });
  await speed.selectOption("fast");
  await dialog.getByLabel("执行权限").selectOption("alwaysAllow");
  await expect(dialog.getByText(/超出沙盒的操作会被阻止/)).toBeVisible();
  await dialog.getByRole("button", { name: "创建会话" }).click();
  const composer = page.locator(".chat-composer");
  await expect(composer).toBeVisible();
  await expect(composer.getByText("GPT-5.4", { exact: true })).toBeVisible();
  await expect(
    composer.getByText("极高 · Fast · 工作区内总是允许"),
  ).toBeVisible();
  expect(chat.reasoningEffort).toBe("xhigh");
  expect(chat.serviceTier).toBe("fast");
  await expect(page.locator(".terminal-canvas")).toHaveCount(0);
  const picker = composer.locator("input[type=file]");
  await picker.setInputFiles({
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
  await page.getByRole("button", { name: "会话设置" }).click();
  const settings = page.getByRole("dialog", { name: "会话设置" });
  await expect(settings.getByLabel("执行权限")).toHaveValue("alwaysAllow");
  await expect(settings.getByLabel("思考强度")).toHaveValue("xhigh");
  await expect(settings.getByLabel("响应速度")).toHaveValue("fast");
  await settings.getByLabel("思考强度").selectOption("high");
  if (process.env.ERGENT_ADVANCED_SCREENSHOTS) {
    const folder = resolve(process.env.ERGENT_ADVANCED_SCREENSHOTS);
    mkdirSync(folder, { recursive: true });
    await settings.screenshot({
      path: resolve(folder, "model-inference-settings-zh.png"),
    });
  }
  await settings.getByLabel("思考强度").selectOption("");
  await settings.getByLabel("响应速度").selectOption({ label: "标准" });
  await settings.getByLabel("执行权限").selectOption("onRequest");
  await settings.getByRole("button", { name: "保存设置" }).click();
  await expect(composer.getByText("按需审批")).toBeVisible();
  expect(chat.reasoningEffort).toBeNull();
  expect(chat.serviceTier).toBe("default");
  await composer.getByRole("button", { name: "会话设置" }).click();
  await settings.getByLabel("响应速度").selectOption("");
  await settings.getByRole("button", { name: "保存设置" }).click();
  await expect(composer.getByText("按需审批", { exact: true })).toBeVisible();
  expect(chat.serviceTier).toBeNull();
  api.legacyModels = true;
  await composer.getByRole("button", { name: "会话设置" }).click();
  await expect(
    settings.getByText("更新设备 Agent 后可选择思考强度和 Fast。"),
  ).toBeVisible();
  await expect(settings.getByLabel("思考强度")).toBeDisabled();
  await expect(settings.getByLabel("响应速度")).toBeDisabled();
  await settings.getByRole("button", { name: "保存设置" }).click();
  await expect(settings).toBeHidden();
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

async function openChatForCommands(page: Page) {
  const workspace = await mockChatWorkspace(page, "移动端会话设置");
  Object.assign(workspace.chat, {
    cwd: "/Users/dev/projects/ErGent/mobile",
    model: "gpt-5.4",
    reasoningEffort: "high",
    serviceTier: "fast",
    permissionMode: "onRequest",
  });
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
  const settings = page.getByRole("dialog", { name: "会话设置" });
  await expect(settings.getByLabel("模型", { exact: true })).toBeFocused();
  await expect(input).toHaveValue("");
  await page.keyboard.press("Escape");
  await input.fill("/permissions");
  await page.getByRole("button", { name: "执行命令" }).click();
  await expect(settings.getByLabel("执行权限")).toBeFocused();
  await page.keyboard.press("Escape");
  await input.fill("/resume");
  await input.press("Enter");
  await expect(page.getByRole("dialog", { name: "会话管理" })).toBeVisible();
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
    const { input, menu, send, sent } = await openChatForCommands(page);
    await input.fill("/");
    const settings = page.getByRole("dialog", { name: "会话设置" });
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
    await expect(settings.getByLabel("响应速度")).toBeFocused();
    await settings.getByRole("button", { name: "关闭弹窗" }).tap();
    await page.setViewportSize({ width: 390, height: 780 });
    await input.fill("/status");
    await menu.getByRole("option", { name: /\/status\b/ }).tap();
    const status = page.getByRole("dialog", { name: "会话状态" });
    await expect(status).toContainText(/gpt-5\.4/i);
    await expect(status).toContainText("Fast");
    await page.keyboard.press("Escape");
    await input.fill("/new");
    await menu.getByRole("option", { name: /\/new\b/ }).tap();
    const create = page.getByRole("dialog", { name: "新建会话" });
    await expect(create).toBeVisible();
    await expect(
      create.getByRole("combobox", { name: "设备", exact: true }),
    ).toHaveValue("mini");
    await expect(create.getByLabel("设备上的工作目录")).toHaveValue(
      "/Users/dev/projects/ErGent/mobile",
    );
    await page.keyboard.press("Escape");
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
