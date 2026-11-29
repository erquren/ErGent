import {
  test,
  expect,
  request as requestFactory,
  type APIRequestContext,
} from "@playwright/test";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { mkdtempSync, readFileSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { randomUUID } from "node:crypto";
import type { BrowserCommand, Event } from "../../packages/protocol-ts";

const root = process.cwd(),
  port = 17779,
  origin = `http://127.0.0.1:${port}`;
const folder = mkdtempSync(join(tmpdir(), "ergent-e2e-"));
const suffix = process.platform === "win32" ? ".exe" : "";
const serverBin = resolve(root, `target/debug/ergent-server${suffix}`),
  agentBin = resolve(root, `target/debug/ergent-client${suffix}`);
const database = join(folder, "server.db"),
  config = join(folder, "agent.json");
const password = "ergent-e2e-password-only";
const fixtureBin = join(folder, "fixture-bin");
mkdirSync(fixtureBin);
if (process.platform !== "win32")
  writeFileSync(
    join(fixtureBin, "codex"),
    `#!/bin/sh\nexec '${process.execPath.replaceAll("'", "'\\''")}' '${resolve(root, "tests/fixtures/codex.cjs").replaceAll("'", "'\\''")}' "$@"\n`,
    { mode: 0o755 },
  );
const children: ChildProcess[] = [];
let server: ChildProcess,
  agent: ChildProcess,
  api: APIRequestContext,
  csrfToken = "",
  machineId = "";
function start(binary: string, args: string[], cwd = root) {
  const child = spawn(binary, args, {
    cwd,
    env: {
      ...process.env,
      PATH: `${fixtureBin}${process.platform === "win32" ? ";" : ":"}${process.env.PATH}`,
      ...(process.platform === "win32" ? {} : { SHELL: "/bin/sh" }),
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stderr?.on("data", (d) => process.stderr.write(d));
  children.push(child);
  return child;
}
function startServer() {
  return start(serverBin, [
    "--database",
    database,
    "run",
    "--listen",
    `127.0.0.1:${port}`,
    "--origin",
    origin,
    "--web",
    resolve(root, "apps/web/dist"),
  ]);
}
async function stop(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode) return;
  const exited = new Promise<void>((r) => child.once("exit", () => r()));
  child.kill("SIGINT");
  await Promise.race([exited, new Promise((r) => setTimeout(r, 4000))]);
  if (child.exitCode === null && !child.signalCode) {
    child.kill("SIGKILL");
    await exited;
  }
}
async function login(client: APIRequestContext, username = "admin") {
  const pre = await client.get("/api/v1/auth/csrf");
  const csrf = (await pre.json()).data.csrfToken;
  const response = await client.post("/api/v1/auth/login", {
    data: { username, password },
    headers: { Origin: origin, "X-CSRF-Token": csrf },
  });
  expect(response.ok()).toBeTruthy();
  return (await response.json()).data.csrfToken;
}
const headers = () => ({ Origin: origin, "X-CSRF-Token": csrfToken });
async function online() {
  await expect
    .poll(
      async () => {
        try {
          return (
            await (await api.get("/api/v1/machines")).json()
          ).data.items.some(
            (m: { id: string; online: boolean }) =>
              m.id === machineId && m.online,
          );
        } catch {
          return false;
        }
      },
      { timeout: 15000 },
    )
    .toBeTruthy();
}

test.beforeAll(async () => {
  const admin = spawnSync(serverBin, ["--database", database, "admin-create"], {
    input: password,
  });
  expect(admin.status, admin.stderr?.toString()).toBe(0);
  server = startServer();
  await expect
    .poll(async () => {
      try {
        return (await fetch(`${origin}/health/ready`)).ok;
      } catch {
        return false;
      }
    })
    .toBeTruthy();
  api = await requestFactory.newContext({ baseURL: origin });
  csrfToken = await login(api);
  const enroll = await api.post("/api/v1/enrollments", {
    data: {},
    headers: headers(),
  });
  const token = (await enroll.json()).data.token;
  const registered = spawnSync(
    agentBin,
    ["--config", config, "enroll", "--server", origin, "--name", "Test Mac"],
    { input: token },
  );
  expect(registered.status, registered.stderr?.toString()).toBe(0);
  machineId = JSON.parse(readFileSync(config, "utf8")).machineId;
  agent = start(agentBin, ["--config", config, "run"], folder);
  await online();
});
test.afterAll(async () => {
  for (const child of [...children].reverse()) await stop(child);
  await api?.dispose();
});

test("real terminals, card switching, browser refresh, server restart, and write ownership", async ({
  page,
  context,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(origin);
  await page.getByLabel("用户名").fill("admin");
  await page.getByLabel("密码").fill(password);
  await page.getByRole("button", { name: "登录" }).click();
  await expect(page.getByRole("heading", { name: "工作台", exact: true })).toBeVisible();
  await page.screenshot({ path: "test-results/workspace-overview.png" });
  await page.getByRole("button", { name: "在 Test Mac 新建终端" }).click();
  await page.getByLabel("终端名称").fill("Build terminal");
  await page.getByRole("button", { name: "创建并连接" }).click();
  await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  await page.locator(".xterm-helper-textarea").focus();
  await page.keyboard.type(
    "export ERGENT_PROBE=still_here; printf 'FIRST_%s\\n' 'SUCCESS'\n",
  );
  await expect(page.locator(".xterm-rows")).toContainText("FIRST_SUCCESS");
  await page.getByRole("button", { name: "在 Test Mac 新建终端" }).click();
  await page.getByLabel("终端名称").fill("Second terminal");
  await page.getByRole("button", { name: "创建并连接" }).click();
  await expect(
    page.getByRole("heading", { name: /Second terminal/ }),
  ).toBeVisible();
  await page
    .locator(".session-card")
    .filter({ hasText: "Build terminal" })
    .click();
  await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  await expect(page.locator(".xterm-rows")).toContainText("FIRST_SUCCESS");
  await page.reload();
  await page
    .locator(".session-card")
    .filter({ hasText: "Build terminal" })
    .click();
  await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  await page.locator(".xterm-helper-textarea").focus();
  await page.keyboard.type('printf "PERSIST_%s\\n" "$ERGENT_PROBE"\n');
  await expect(page.locator(".xterm-rows")).toContainText("PERSIST_still_here");
  const second = await context.newPage();
  await second.goto(origin);
  await second
    .locator(".session-card")
    .filter({ hasText: "Build terminal" })
    .click();
  await expect(second.getByRole("button", { name: "接管终端" })).toBeVisible();
  await second.getByRole("button", { name: "接管终端" }).click();
  await expect(second.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  await expect(page.getByRole("button", { name: "接管终端" })).toBeVisible();
  await second.close();
  await page.getByRole("button", { name: "接管终端" }).click();
  await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  // Preserve the existing xterm, including scrollback, across a transport restart.
  await page.locator(".xterm-helper-textarea").focus();
  await page.keyboard.type(
    "printf 'HISTORY_START\\n'; i=0; while [ \"$i\" -lt 70 ]; do printf 'HISTORY_%s\\n' \"$i\"; i=$((i+1)); done\n",
  );
  await expect(page.locator(".xterm-rows")).toContainText("HISTORY_69");
  await page.locator(".xterm").evaluate((element) => {
    (element as HTMLElement).dataset.reconnectProbe = "original";
  });
  await page.locator(".xterm-viewport").evaluate((element) => {
    element.scrollTop = 0;
  });
  await expect(page.locator(".xterm-rows")).toContainText("FIRST_SUCCESS");
  await stop(server);
  server = startServer();
  await online();
  await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible({
    timeout: 15000,
  });
  await page.locator(".xterm-helper-textarea").focus();
  await expect(page.locator(".xterm")).toHaveAttribute(
    "data-reconnect-probe",
    "original",
  );
  await expect(page.locator(".xterm-rows")).toContainText("FIRST_SUCCESS");
  await page.keyboard.type('printf "RESTART_%s\\n" "$ERGENT_PROBE"\n');
  await expect(page.locator(".xterm-rows")).toContainText("RESTART_still_here");
  await page.screenshot({ path: "test-results/workspace-terminal.png" });
  expect(errors).toEqual([]);
});

test("create selects its result before delayed inventory arrives", async ({
  browser,
}) => {
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  let holdInventory = false;
  type Chunk = Extract<Event, { type: "inventory.chunk" }>;
  let initialInventory: Chunk[] | undefined;
  const held: Chunk[][] = [];
  let deliver: ((inventory: Chunk[]) => void) | undefined;
  await page.routeWebSocket("**/api/v1/ws/browser", (socket) => {
    const upstream = socket.connectToServer();
    let pending: Chunk[] = [];
    let nextTransfer = 1n;
    initialInventory = undefined;
    held.length = 0;
    // The fixture delays logical snapshots, not partial wire transfers. Each
    // delivery (including a stale snapshot) needs a fresh connection-local ID.
    deliver = (inventory) => {
      const transferId = (nextTransfer++).toString();
      for (const chunk of inventory)
        socket.send(
          JSON.stringify({
            ...chunk,
            payload: { ...chunk.payload, transferId },
          }),
        );
    };
    upstream.onMessage((message) => {
      const event: Event = JSON.parse(message.toString());
      if (event.type === "inventory.chunk") {
        expect(event.payload.index).toBe(pending.length);
        pending.push(event);
        if (!event.payload.last) return;
        const inventory = pending;
        pending = [];
        initialInventory ??= inventory;
        if (holdInventory) held.push(inventory);
        else deliver!(inventory);
        return;
      }
      socket.send(message);
    });
  });
  let sessionId: string | undefined;
  try {
    await page.goto(origin);
    await expect(
      page.getByRole("button", { name: "在 Test Mac 新建终端" }),
    ).toBeEnabled();
    holdInventory = true;
    await page.getByRole("button", { name: "在 Test Mac 新建终端" }).click();
    await page.getByLabel("终端名称").fill("Inventory race terminal");
    const created = page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        response.url().endsWith(`/machines/${machineId}/sessions`),
    );
    await page.getByRole("button", { name: "创建并连接" }).click();
    sessionId = (await (await created).json()).data.sessionId;
    await expect(
      page.getByRole("heading", { name: /Inventory race terminal/ }),
    ).toBeVisible();
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    expect(initialInventory).toBeDefined();
    deliver!(initialInventory!); // An older inventory must not erase the created card.
    await expect(
      page.getByRole("heading", { name: /Inventory race terminal/ }),
    ).toBeVisible();
    await expect.poll(() => held.length).toBeGreaterThan(0);
    holdInventory = false;
    for (const inventory of held.splice(0)) deliver!(inventory);
    await expect(
      page
        .locator(".session-card")
        .filter({ hasText: "Inventory race terminal" }),
    ).toHaveCount(1);
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("printf 'CREATE_%s\\n' 'RACE_OK'\n");
    await expect(page.locator(".xterm-rows")).toContainText("CREATE_RACE_OK");
  } finally {
    await context.close();
    if (sessionId)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
  }
});

for (const mobile of [false, true]) {
  test(`terminal bottom row stays visible at adjacent ${mobile ? "mobile" : "desktop"} heights`, async ({
    browser,
  }) => {
    const width = mobile ? 390 : 1440;
    const fullHeight = mobile ? 844 : 960;
    const compactHeight = mobile ? 440 : 620;
    const context = await browser.newContext({
      locale: "zh-CN",
      viewport: { width, height: fullHeight },
      isMobile: mobile,
      hasTouch: mobile,
      storageState: await api.storageState(),
    });
    const page = await context.newPage();
    const recoveryFrames: unknown[] = [];
    let traceExpansion = false;
    page.on("websocket", (ws) => {
      for (const direction of ["framesent", "framereceived"] as const)
        ws.on(direction, (frame) => {
          try {
            const event = JSON.parse(String(frame.payload));
            if (
              [
                "terminal.attach",
                "terminal.sync",
                "terminal.resync",
                "terminal.resize",
                "terminal.lease.changed",
              ].includes(event.type) ||
              (traceExpansion &&
                [
                  "terminal.snapshot",
                  "terminal.input",
                  "terminal.input.ack",
                  "terminal.input.rejected",
                ].includes(event.type)) ||
              (traceExpansion &&
                event.type === "terminal.output" &&
                event.payload.dataBase64)
            ) {
              recoveryFrames.push({
                time: Date.now(),
                direction,
                ...event,
                decoded: event.payload.dataBase64
                  ? Buffer.from(event.payload.dataBase64, "base64").toString(
                      "utf8",
                    )
                  : undefined,
              });
              if (recoveryFrames.length > 120) recoveryFrames.shift();
            }
          } catch {}
        });
    });
    const title = `Terminal fit ${mobile ? "mobile" : "desktop"}`;
    const response = await api.post(`/api/v1/machines/${machineId}/sessions`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: { title, cwd: folder, cols: 80, rows: 24 },
    });
    expect(response.ok()).toBeTruthy();
    const sessionId = (await response.json()).data.sessionId;
    try {
      await page.goto(origin);
      if (mobile)
        await page.getByRole("button", { name: "设备 / 终端" }).click();
      await page.locator(".session-card").filter({ hasText: title }).click();
      await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();

      // Sweep more than a cell's height in one-pixel steps: rounding can hide
      // the padding error at one height and clip the last row at the next.
      // Restore and shrink again to cover keyboard-like viewport changes.
      const heights = [
        ...Array.from({ length: 24 }, (_, i) => compactHeight + i),
        fullHeight,
        compactHeight,
      ];
      for (const [index, height] of heights.entries()) {
        if (index === 24) {
          traceExpansion = true;
          recoveryFrames.length = 0;
        }
        await page.setViewportSize({ width, height });
        await page.evaluate(
          () =>
            new Promise<void>((resolve) =>
              requestAnimationFrame(() =>
                requestAnimationFrame(() => resolve()),
              ),
            ),
        );
        // Geometry changes explicitly resync before accepting further input.
        await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
        const marker = `FIT_BOTTOM_${index}`;
        await page.locator(".xterm-helper-textarea").focus();
        await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
        // CUP clamps to the last row. Keep the prompt and cursor there too.
        await page.keyboard.type(`printf '\\033[999;1H${marker}'\n`);
        try {
          await expect(page.locator(".xterm-rows > div").last()).toContainText(
            marker,
          );
        } catch (error) {
          console.error(
            "terminal resize diagnostics",
            JSON.stringify({
              height,
              marker,
              frames: recoveryFrames,
              rows: await page.locator(".xterm-rows > div").allTextContents(),
              status: await page.locator(".terminal-status").textContent(),
            }),
          );
          throw error;
        }
        await expect
          .poll(async () =>
            page.evaluate(() => {
              const canvas = document.querySelector(".terminal-canvas")!;
              const bounds = canvas.getBoundingClientRect();
              const style = getComputedStyle(canvas);
              const bottom = bounds.bottom - parseFloat(style.paddingBottom);
              const screen = document
                .querySelector(".xterm-screen")!
                .getBoundingClientRect();
              const cursor = document
                .querySelector(".xterm-cursor")
                ?.getBoundingClientRect();
              const status = document
                .querySelector(".terminal-status")!
                .getBoundingClientRect();
              return (
                screen.bottom <= bottom + 0.5 &&
                cursor !== undefined &&
                cursor.bottom <= bottom + 0.5 &&
                cursor.top >= bounds.top + parseFloat(style.paddingTop) - 0.5 &&
                screen.bottom <= status.top + 0.5
              );
            }),
          )
          .toBeTruthy();
      }
    } finally {
      await context.close();
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
    }
  });
}

test("mobile layout, terminal shortcuts and compact viewport", async ({
  browser,
}) => {
  const context = await browser.newContext({
    locale: "zh-CN",
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  const inputs: string[] = [];
  page.on("websocket", (ws) =>
    ws.on("framesent", ({ payload }) => {
      const message = JSON.parse(payload.toString());
      if (message.type === "terminal.input")
        inputs.push(
          Buffer.from(message.payload.dataBase64, "base64").toString(),
        );
    }),
  );
  const response = await api.post(`/api/v1/machines/${machineId}/sessions`, {
    headers: { ...headers(), "Idempotency-Key": randomUUID() },
    data: { title: "Mobile terminal", cwd: folder, cols: 80, rows: 24 },
  });
  const sessionId = (await response.json()).data.sessionId;
  try {
    await page.goto(origin);
    await expect(page.locator(".sidebar")).toBeHidden();
    await page.getByRole("button", { name: "设备 / 终端" }).tap();
    await page.getByRole("button", { name: /Mobile terminal/ }).tap();
    await expect(page.locator(".sidebar")).toBeHidden();
    for (const name of ["Ctrl", "Ctrl+C", "Tab"])
      await expect(
        page.getByRole("button", { name, exact: true }),
      ).toBeHidden();
    await page.getByRole("button", { name: "更多快捷键", exact: true }).tap();
    await expect(
      page.getByRole("button", {
        name: "Ctrl+C",
        exact: true,
        includeHidden: true,
      }),
    ).toBeEnabled();
    await page.getByRole("button", { name: "Tab", exact: true }).tap();
    await page
      .getByRole("button", { name: "Ctrl+C", exact: true, includeHidden: true })
      .tap();
    await page.getByRole("button", { name: "Ctrl", exact: true }).tap();
    await page.getByRole("button", { name: "发送 Ctrl+L", exact: true }).tap();
    await expect(
      page.getByRole("button", { name: "Ctrl", exact: true }),
    ).toHaveAttribute("aria-pressed", "false");
    await page.getByRole("button", { name: "方向↑", exact: true }).tap();
    await expect.poll(() => inputs).toEqual(["\t", "\x03", "\x0c", "\x1b[A"]);
    await page.getByRole("button", { name: "收起快捷键", exact: true }).tap();
    await expect(page.locator(".primary-keys button")).toHaveText([
      "键盘",
      "上一页",
      "下一页",
      "回到最新",
      "Esc",
      "↑",
      "",
    ]);
    await expect(
      page.getByRole("button", { name: "Ctrl+D", exact: true }),
    ).toBeHidden();
    await page.locator(".xterm-screen").tap();
    await expect(page.locator(".xterm-helper-textarea")).not.toBeFocused();
    await page.getByRole("button", { name: "键盘", exact: true }).tap();
    await expect(page.locator(".xterm-helper-textarea")).toBeFocused();
    await page.getByRole("button", { name: "更多快捷键", exact: true }).tap();
    await page.keyboard.type("garbage");
    await page.getByRole("button", { name: "Ctrl+U", exact: true }).tap();
    // cmd uses Escape to clear a line; Ctrl+U is a Unix shell binding.
    if (process.platform === "win32") await page.keyboard.press("Escape");
    await page.keyboard.type(
      process.platform === "win32" ? "echo MOBILE_^OK" : "printf MOBILE_OK",
    );
    await page.getByRole("button", { name: "Enter", exact: true }).tap();
    await expect(page.locator(".xterm-rows")).toContainText("MOBILE_OK");
    await page.getByRole("button", { name: "收起快捷键", exact: true }).tap();
    await expect(page.locator(".extra-keys")).toBeHidden();
    await expect(
      page.getByRole("button", {
        name: "Ctrl+C",
        exact: true,
        includeHidden: true,
      }),
    ).toBeEnabled();
    await page.keyboard.type(
      process.platform === "win32"
        ? "for /L %i in (1,1,100) do @echo HISTORY_%i\r"
        : "seq 1 100 | sed 's/^/HISTORY_/'\r",
    );
    await expect(page.locator(".xterm-rows")).toContainText("HISTORY_100");
    const viewportElement = page.locator(".xterm-viewport");
    const bottom = await viewportElement.evaluate((el) => el.scrollTop);
    expect(bottom).toBeGreaterThan(0);
    const screen = (await page.locator(".xterm-screen").boundingBox())!;
    const cdp = await context.newCDPSession(page);
    const x = screen.x + screen.width / 2;
    const y = screen.y + 40;
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchStart",
      touchPoints: [{ x, y }],
    });
    for (let delta = 20; delta <= 160; delta += 20) {
      await cdp.send("Input.dispatchTouchEvent", {
        type: "touchMove",
        touchPoints: [{ x, y: y + delta }],
      });
    }
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchEnd",
      touchPoints: [],
    });
    await expect
      .poll(() => viewportElement.evaluate((el) => el.scrollTop))
      .toBeLessThan(bottom);
    await expect(page.locator(".xterm-helper-textarea")).toBeFocused();
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchStart",
      touchPoints: [{ x, y: y + 160 }],
    });
    for (let delta = 140; delta >= 0; delta -= 20) {
      await cdp.send("Input.dispatchTouchEvent", {
        type: "touchMove",
        touchPoints: [{ x, y: y + delta }],
      });
    }
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchEnd",
      touchPoints: [],
    });
    await expect
      .poll(() => viewportElement.evaluate((el) => el.scrollTop))
      .toBe(bottom);
    await cdp.detach();
    await page.getByRole("button", { name: "复制终端内容", exact: true }).tap();
    const copyDialog = page.getByRole("dialog", { name: "复制终端内容" });
    const copyText = copyDialog.getByRole("textbox", { name: "待复制文本" });
    await expect(copyText).toHaveAttribute("readonly", "");
    await expect(copyText).not.toBeFocused();
    await expect(copyText).toHaveValue(/HISTORY_100/);
    await copyDialog.getByRole("button", { name: "已有滚动记录" }).tap();
    await expect(copyText).toHaveValue(/HISTORY_1\r?\n/);
    // Exercise the insecure-context fallback with the textarea inside the modal.
    await page.evaluate(() => {
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: undefined,
      });
      document.execCommand = (command) => {
        const field = document.activeElement as HTMLTextAreaElement;
        if (command !== "copy" || !field.closest("dialog[open]")) return false;
        document.body.dataset.copiedText = field.value.slice(
          field.selectionStart,
          field.selectionEnd,
        );
        return true;
      };
    });
    await copyText.evaluate((element: HTMLTextAreaElement) => {
      element.focus();
      element.setSelectionRange(0, 12);
      element.dispatchEvent(new Event("select"));
    });
    await copyDialog.getByRole("button", { name: "复制选中文字" }).tap();
    await expect(copyDialog.getByRole("status")).toHaveText("已复制");
    expect(await page.evaluate(() => document.body.dataset.copiedText)).toBe(
      (await copyText.inputValue()).slice(0, 12),
    );
    await copyDialog
      .getByRole("button", { name: "当前画面", exact: true })
      .tap();
    await copyDialog.getByRole("button", { name: "复制全部文本" }).tap();
    await expect(copyDialog.getByRole("status")).toHaveText("已复制");
    expect(await page.evaluate(() => document.body.dataset.copiedText)).toBe(
      await copyText.inputValue(),
    );
    await copyDialog.getByRole("button", { name: "关闭复制面板" }).tap();
    await expect(page.locator(".xterm-helper-textarea")).not.toBeFocused();
    await expect(
      page.getByRole("button", { name: "键盘", exact: true }),
    ).toBeEnabled();
    await page.getByRole("button", { name: "键盘", exact: true }).tap();
    for (const viewport of [
      { width: 390, height: 400 },
      { width: 844, height: 390 },
      { width: 320, height: 568 },
    ]) {
      await page.setViewportSize(viewport);
      await expect
        .poll(async () =>
          page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        )
        .toBeTruthy();
      const canvas = await page.locator(".terminal-canvas").boundingBox();
      expect(canvas!.width).toBeGreaterThan(250);
      expect(canvas!.height).toBeGreaterThan(50);
      expect(canvas!.y).toBeLessThan(110);
      await expect(page.locator(".mobile-workspace-title")).toHaveText(
        "Mobile terminal",
      );
      const keys = await page.locator(".terminal-keys").boundingBox();
      expect(keys!.height).toBeLessThan(65);
      expect(keys!.y + keys!.height).toBeLessThanOrEqual(viewport.height);
      await expect(page.locator(".sidebar")).toBeHidden();
    }
    await page.screenshot({ path: "test-results/mobile-terminal.png" });
    await page.setViewportSize({ width: 1440, height: 960 });
    await expect(page.locator(".desktop-workspace-title")).toBeVisible();
    await expect(page.locator(".mobile-workspace-title")).toBeHidden();
    await expect(page.locator(".page-heading h1")).toContainText(
      "Mobile terminal",
    );
    await expect(page.locator(".page-heading h1")).toBeVisible();
    await expect(page.locator(".page-heading p")).toHaveCount(0);
    await expect(page.locator(".terminal-toolbar")).toBeVisible();
    await page.locator(".desktop-nav-toggle").click();
    await expect(page.locator(".sidebar")).toBeHidden();
    await page
      .getByRole("button", { name: "展开设备列表", exact: true })
      .click();
    await expect(page.locator(".sidebar")).toBeVisible();
    await page.screenshot({ path: "test-results/mobile-terminal-desktop.png" });
  } finally {
    await context.close();
    await api.post(`/api/v1/sessions/${sessionId}/close`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: {},
    });
  }
});

test("Codex-like cursor queries survive detached viewers, switching and resize without duplicate replies", async ({
  browser,
}) => {
  test.skip(process.platform === "win32", "Raw PTY fixture uses a POSIX shell");
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  const sessions: string[] = [];
  const auditPath = join(folder, `tui-audit-${randomUUID()}.json`);
  const controlPath = join(folder, `tui-control-${randomUUID()}.json`);
  const title = "Codex query recovery";
  const inputs: string[] = [];
  const watchInputs = (viewer: import("@playwright/test").Page) => {
    viewer.on("websocket", (socket) => {
      socket.on("framesent", ({ payload }) => {
        const message = JSON.parse(payload.toString());
        if (message.type === "terminal.input")
          inputs.push(
            Buffer.from(message.payload.dataBase64, "base64").toString(),
          );
      });
    });
  };
  const readAudit = () => {
    try {
      return JSON.parse(readFileSync(auditPath, "utf8"));
    } catch {
      return undefined;
    }
  };
  const trigger = (id: number) =>
    writeFileSync(controlPath, JSON.stringify({ id }));
  const completed = async (id: number) => {
    await expect.poll(() => readAudit()?.errors).toEqual([]);
    await expect.poll(() => readAudit()?.completed, { timeout: 8000 }).toBe(id);
    expect(readAudit().replies).toHaveLength(id * 4);
    expect(readAudit().unexpected).toEqual([]);
    expect(readAudit().errors).toEqual([]);
  };
  const connected = (viewer = page) =>
    expect(viewer.getByText("已连接 · 输入在设备上执行")).toBeVisible();
  const select = async (name: string, viewer = page) => {
    await viewer.locator(".session-card").filter({ hasText: name }).click();
  };
  watchInputs(page);
  try {
    for (const name of [title, "Query switching target"]) {
      const response = await api.post(
        `/api/v1/machines/${machineId}/sessions`,
        {
          headers: { ...headers(), "Idempotency-Key": randomUUID() },
          data: { title: name, cwd: folder, cols: 80, rows: 24 },
        },
      );
      expect(response.ok()).toBeTruthy();
      sessions.push((await response.json()).data.sessionId);
    }
    await page.goto(origin);
    await select(title);
    await connected();
    const quote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type(
      `${quote(process.execPath)} ${quote(resolve(root, "tests/fixtures/codex-tui.cjs"))} ${quote(controlPath)} ${quote(auditPath)}\n`,
    );
    await expect.poll(() => readAudit()?.ready).toBe(true);
    await expect(page.locator(".xterm-rows")).toContainText("CODEX_TUI_FRAME");
    inputs.length = 0;

    // No viewer has attached to this query's output. A browser-only responder
    // cannot unblock the raw-mode application, even if it later sees a snapshot.
    await select("Query switching target");
    await connected();
    trigger(1);
    await completed(1);
    await select(title);
    await connected();
    await expect(page.locator(".xterm-rows")).toContainText("TURN_1_COMPLETE");
    await expect(page.locator(".xterm-rows")).toContainText(
      "PERSISTENT_CONTEXT",
    );

    trigger(2);
    await completed(2);
    await expect(page.locator(".xterm-rows")).toContainText("TURN_2_COMPLETE");

    // Resize while a query batch is in flight, exercising snapshot recovery.
    trigger(3);
    await page.setViewportSize({ width: 1100, height: 720 });
    await connected();
    await completed(3);
    await expect(page.locator(".xterm-rows")).toContainText("TURN_3_COMPLETE");

    for (let id = 4; id <= 6; id++) {
      await select("Query switching target");
      trigger(id);
      await select(title);
      await select("Query switching target");
      await select(title);
      await connected();
      await completed(id);
      await expect(page.locator(".xterm-rows")).toContainText(
        `TURN_${id}_COMPLETE`,
      );
    }

    // Both real xterms consume the same output, only one owns the input lease.
    const second = await context.newPage();
    watchInputs(second);
    await second.goto(origin);
    await select(title, second);
    await expect(
      second.getByRole("button", { name: "接管终端" }),
    ).toBeVisible();
    trigger(7);
    await completed(7);
    for (const viewer of [page, second]) {
      await expect(viewer.locator(".xterm-rows")).toContainText(
        "TURN_7_COMPLETE",
      );
      await expect(viewer.locator(".xterm-rows")).toContainText(
        "PERSISTENT_CONTEXT",
      );
    }
    // Wait until both renderers have consumed the query output, then verify
    // neither generated a browser input frame (including a rejected duplicate).
    expect(inputs).toEqual([]);
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("k");
    for (const viewer of [page, second]) {
      await expect(viewer.locator(".xterm-rows")).toContainText(
        "FOLLOW_UP_KEY_ACCEPTED",
      );
      await expect(viewer.locator(".xterm-rows")).toContainText(
        "CODEX_TUI_FRAME",
      );
      await expect(viewer.locator(".xterm-rows")).toContainText(
        "PERSISTENT_CONTEXT",
      );
    }
    expect(readAudit().keys).toEqual(["k"]);
    expect(readAudit().replies).toHaveLength(28);
    expect(readAudit().unexpected).toEqual([]);
    expect(readAudit().errors).toEqual([]);
    expect(inputs).toEqual(["k"]);
  } finally {
    await context.close();
    for (const sessionId of sessions)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
  }
});

test("device management revokes offline enrollment and rejects its old credential", async ({
  browser,
}) => {
  const tokenResponse = await api.post("/api/v1/enrollments", {
    headers: headers(),
    data: {},
  });
  expect(tokenResponse.ok()).toBeTruthy();
  const enrolled = await api.post("/api/v1/agent/enroll", {
    data: {
      enrollmentToken: (await tokenResponse.json()).data.token,
      name: "Device to remove",
      os: "linux",
      arch: "x86_64",
    },
  });
  expect(enrolled.ok()).toBeTruthy();
  const device = (await enrolled.json()).data;
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  try {
    const page = await context.newPage();
    await page.goto(origin);
    await page.getByRole("button", { name: "设备管理", exact: true }).click();
    const drawer = page.getByRole("dialog", { name: "设备管理", exact: true });
    await expect(
      drawer.getByRole("listitem").filter({ hasText: "Device to remove" }),
    ).toContainText("离线");
    await drawer
      .getByRole("button", { name: "管理 Device to remove", exact: true })
      .click();
    await page.getByRole("button", { name: "移除设备", exact: true }).click();
    await page
      .getByRole("dialog", { name: "移除「Device to remove」？", exact: true })
      .getByRole("button", { name: "移除设备", exact: true })
      .click();
    await expect(
      drawer.getByRole("heading", { name: "Device to remove", exact: true }),
    ).toHaveCount(0);
    await page.reload();
    await expect(
      page.locator(".device-card").filter({ hasText: "Test Mac" }),
    ).toBeVisible();
    await expect(
      page.locator(".device-card").filter({ hasText: "Device to remove" }),
    ).toHaveCount(0);
    const reconnect = await api.get("/api/v1/ws/agent", {
      headers: {
        Authorization: `Bearer ${device.secret}`,
        Connection: "Upgrade",
        Upgrade: "websocket",
        "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
        "Sec-WebSocket-Version": "13",
        "Sec-WebSocket-Protocol": "ergent.preview.v3",
      },
    });
    expect(reconnect.status()).toBe(401);
  } finally {
    await context.close();
    await api.post(`/api/v1/machines/${device.machineId}/revoke`, {
      headers: headers(),
      data: {},
    });
  }
});

test("rename persists across reconnect and exited terminals disappear", async ({
  browser,
}) => {
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  const observer = await context.newPage();
  try {
    await page.goto(origin);
    await observer.goto(origin);
    await page
      .getByRole("button", { name: "管理 Test Mac", exact: true })
      .first()
      .click();
    await page.getByRole("button", { name: "重命名设备", exact: true }).click();
    await page.getByLabel("设备名称", { exact: true }).fill("研发机 ARM64");
    await page.getByRole("button", { name: "保存名称" }).click();
    await expect(observer.locator(".machine-name")).toContainText(
      "研发机 ARM64",
    );
    await stop(server);
    server = startServer();
    await online();
    await page.reload();
    await expect(page.locator(".machine-name")).toContainText("研发机 ARM64");
    for (const name of [" ", "x".repeat(121), "bad\nname"]) {
      expect(
        (
          await api.patch(`/api/v1/machines/${machineId}`, {
            headers: headers(),
            data: { name },
          })
        ).status(),
      ).toBe(422);
    }
    expect(
      (
        await api.patch(`/api/v1/machines/${machineId}`, {
          data: { name: "forged" },
        })
      ).status(),
    ).toBe(403);
    for (const title of ["Exit naturally", "Close explicitly"]) {
      await page
        .getByRole("button", { name: "在 研发机 ARM64 新建终端", exact: true })
        .click();
      await page.getByLabel("终端名称").fill(title);
      await page.getByRole("button", { name: "创建并连接" }).click();
      await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
      if (title === "Exit naturally") {
        await page.locator(".xterm-helper-textarea").focus();
        await page.keyboard.type("printf 'FINAL_%s\\n' 'TAIL'; exit\n");
      } else {
        await page
          .getByRole("button", { name: "结束终端", exact: true })
          .click();
        await page
          .getByRole("button", { name: "确认结束", exact: true })
          .click();
      }
      await expect(
        page.locator(".session-card").filter({ hasText: title }),
      ).toHaveCount(0);
      await expect(page.getByText("终端已退出 · 最后输出已接收")).toBeVisible();
      await expect(page.getByRole("heading", { name: title })).toBeVisible();
      if (title === "Exit naturally")
        await expect(page.locator(".xterm-rows")).toContainText("FINAL_TAIL");
      await expect(
        page.getByRole("button", {
          name: "Ctrl+C",
          exact: true,
          includeHidden: true,
        }),
      ).toBeDisabled();
      await page.getByRole("button", { name: "关闭已结束的终端视图" }).click();
      await expect(
        page.getByRole("heading", { name: "工作台", exact: true }),
      ).toBeVisible();
      await expect(
        observer.locator(".session-card").filter({ hasText: title }),
      ).toHaveCount(0);
      await page.reload();
      await expect(
        page.locator(".session-card").filter({ hasText: title }),
      ).toHaveCount(0);
    }
  } finally {
    await api.patch(`/api/v1/machines/${machineId}`, {
      headers: headers(),
      data: { name: "Test Mac" },
    });
    await context.close();
  }
});

test("Codex hooks report neutral states, notify once and survive reconnect", async ({
  browser,
}) => {
  test.skip(process.platform === "win32", "Unix offline Codex fixture");
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  let sessionId = "";
  try {
    const created = await api.post(`/api/v1/machines/${machineId}/sessions`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: { title: "Codex status probe", cwd: folder, cols: 100, rows: 30 },
    });
    sessionId = (await created.json()).data.sessionId;
    await page.goto(origin);
    await page
      .locator(".session-card")
      .filter({ hasText: "Codex status probe" })
      .click();
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    const send = async (text: string) => {
      await page.locator(".xterm-helper-textarea").focus();
      await page.keyboard.type(text + "\n");
    };
    await send('"$ERGENT_AGENT_BIN" codex');
    await expect(page.locator(".tool-summary")).toContainText(
      "已启动 · 等待任务",
    );
    await expect(page.locator(".xterm-rows")).toContainText(
      "CODEX_FIXTURE_READY",
    );
    await send("prompt");
    await expect(page.locator(".tool-summary")).toContainText("处理中");
    await send("approval");
    await expect(page.locator(".tool-summary")).toContainText("等待确认");
    await expect(page.locator(".tool-notifications")).toContainText("等待确认");
    await page.getByRole("button", { name: "关闭工具通知" }).click();
    await send("resume");
    await expect(page.locator(".tool-summary")).toContainText("处理中");
    await send("finish");
    await expect(page.locator(".tool-summary")).toContainText("本轮已完成");
    await expect(page.locator(".tool-notification")).toHaveCount(1);
    await send("finish");
    await expect(page.locator(".xterm-rows")).toContainText(
      "FIXTURE_ACK_finish",
    );
    await expect(page.locator(".tool-notification")).toHaveCount(1);
    const inventory = await (
      await api.get(`/api/v1/machines/${machineId}/sessions`)
    ).text();
    expect(inventory).not.toContain("PRIVATE_PROMPT_SENTINEL");
    expect(inventory).not.toContain("PRIVATE_ANSWER_SENTINEL");
    await stop(server);
    server = startServer();
    await online();
    await page.reload();
    await page
      .locator(".session-card")
      .filter({ hasText: "Codex status probe" })
      .click();
    await expect(page.locator(".tool-summary")).toContainText("本轮已完成");
    await expect(page.locator(".tool-notification")).toHaveCount(0);
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    await send("prompt");
    await expect(page.locator(".tool-summary")).toContainText("处理中");
    await send("interrupt");
    await expect(page.locator(".tool-summary")).toContainText("已中断");
    await send("quit");
    await expect(page.locator(".tool-summary")).toContainText("已退出");
  } finally {
    await context.close();
    if (sessionId)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
  }
});

test("terminal preferences persist and themes update without interrupting the PTY", async ({
  browser,
}) => {
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
    colorScheme: "dark",
  });
  const page = await context.newPage();
  const observer = await context.newPage();
  let sessionId = "";
  try {
    await page.goto(origin);
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await expect(
      page.getByRole("button", { name: "网页外观", exact: true }),
    ).toHaveAttribute("data-value", "system");
    const created = await api.post(`/api/v1/machines/${machineId}/sessions`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: { title: "Theme probe", cwd: folder, cols: 80, rows: 24 },
    });
    sessionId = (await created.json()).data.sessionId;
    await page
      .locator(".session-card")
      .filter({ hasText: "Theme probe" })
      .click();
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("export THEME_PROBE=alive\n");
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(0, 0, 0)",
    );
    await expect(page.locator(".xterm-screen")).toHaveCSS(
      "color",
      "rgb(255, 255, 255)",
    );
    await observer.goto(origin);
    await page.getByRole("button", { name: "重命名终端", exact: true }).click();
    await page.getByLabel("终端名称", { exact: true }).fill("编译工作台");
    await page.getByRole("button", { name: "保存名称" }).click();
    await expect(
      observer.locator(".session-card").filter({ hasText: "编译工作台" }),
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { name: /编译工作台/ }),
    ).toBeVisible();
    await page.getByRole("button", { name: "网页外观", exact: true }).click();
    await page.getByRole("button", { name: "白天模式", exact: true }).click();
    await expect(observer.locator("html")).toHaveAttribute(
      "data-theme",
      "light",
    );
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(255, 255, 255)",
    );
    await expect(page.locator(".xterm-screen")).toHaveCSS(
      "color",
      "rgb(0, 0, 0)",
    );
    await page.screenshot({ path: "test-results/theme-light.png" });
    await page.getByRole("button", { name: "终端配色", exact: true }).click();
    await page.screenshot({ path: "test-results/glass-palette.png" });
    await page.keyboard.press("Escape");
    await expect(
      page.getByRole("button", { name: "终端配色", exact: true }),
    ).toBeFocused();
    await expect(page.locator(".glass-panel")).toHaveCount(0);
    await page
      .getByRole("button", { name: "Codex 状态接入说明", exact: true })
      .click();
    await expect(page.locator(".tool-help-content")).toContainText(
      "setup-codex",
    );
    await page.getByRole("heading", { name: /编译工作台/ }).click();
    await expect(page.locator(".glass-panel")).toHaveCount(0);

    await page.getByRole("button", { name: "终端配色", exact: true }).click();
    await page.getByRole("button", { name: "Dracula", exact: true }).click();
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(40, 42, 54)",
    );
    await page.getByRole("button", { name: "网页外观", exact: true }).click();
    await page.getByRole("button", { name: "黑夜模式", exact: true }).click();
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(40, 42, 54)",
    );
    for (const data of [
      { title: " " },
      { title: "x".repeat(121) },
      { title: "bad\nname" },
      { terminalTheme: "unknown" },
      {},
    ]) {
      expect(
        (
          await api.patch(`/api/v1/sessions/${sessionId}`, {
            headers: headers(),
            data,
          })
        ).status(),
      ).toBe(422);
    }
    const anon = await requestFactory.newContext({ baseURL: origin });
    expect(
      (
        await anon.patch(`/api/v1/sessions/${sessionId}`, {
          headers: { Origin: origin },
          data: { title: "forbidden" },
        })
      ).status(),
    ).toBe(401);
    await anon.dispose();
    expect(
      (
        await api.patch(`/api/v1/sessions/${sessionId}`, {
          data: { title: "forbidden" },
        })
      ).status(),
    ).toBe(403);
    await stop(server);
    server = startServer();
    await online();
    await page.reload();
    await expect(
      page.getByRole("button", { name: "网页外观", exact: true }),
    ).toHaveAttribute("data-value", "dark");
    await page
      .locator(".session-card")
      .filter({ hasText: "编译工作台" })
      .click();
    await expect(
      page.getByRole("button", { name: "终端配色", exact: true }),
    ).toHaveAttribute("data-value", "dracula");
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("printf 'THEME_%s\\n' \"$THEME_PROBE\"\n");
    await expect(page.locator(".xterm-rows")).toContainText("THEME_alive");
    await page.getByRole("button", { name: "终端配色", exact: true }).click();
    await page.getByRole("button", { name: "跟随网页", exact: true }).click();
    await page.screenshot({ path: "test-results/theme-dark.png" });
    await page.getByRole("button", { name: "网页外观", exact: true }).click();
    await page.getByRole("button", { name: "跟随系统", exact: true }).click();
    await page.emulateMedia({ colorScheme: "light" });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(255, 255, 255)",
    );
    await page.emulateMedia({ colorScheme: "dark" });
    await expect(page.locator(".terminal-frame")).toHaveCSS(
      "background-color",
      "rgb(0, 0, 0)",
    );
  } finally {
    await context.close();
    if (sessionId)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
  }
});

test("language follows the device, persists across tabs, and keeps the terminal alive", async ({
  browser,
}) => {
  for (const [locale, expected] of [
    ["zh-TW", "zh-CN"],
    ["en-US", "en"],
    ["fr-FR", "en"],
  ]) {
    const context = await browser.newContext({ locale });
    const page = await context.newPage();
    await page.goto(origin);
    await expect(page.locator("html")).toHaveAttribute("lang", expected);
    await expect(
      page.getByRole("button", {
        name: expected === "en" ? "Sign in" : "登录",
        exact: true,
      }),
    ).toBeVisible();
    await context.close();
  }
  const context = await browser.newContext({
    locale: "en-US",
    storageState: await api.storageState(),
  });
  const page = await context.newPage();
  const observer = await context.newPage();
  let sessionId = "",
    sockets = 0;
  page.on("websocket", () => sockets++);
  let holdSync = false;
  let releaseSync: (() => void) | undefined;
  let inputFrames = 0;
  await page.routeWebSocket("**/api/v1/ws/browser", (socket) => {
    const upstream = socket.connectToServer();
    socket.onMessage((message) => {
      const command: BrowserCommand = JSON.parse(message.toString());
      if (command.type === "terminal.input") inputFrames++;
      upstream.send(message);
    });
    upstream.onMessage((message) => {
      const event: Event = JSON.parse(message.toString());
      if (holdSync && event.type === "terminal.sync") {
        releaseSync = () => socket.send(message);
        return;
      }
      socket.send(message);
    });
  });
  try {
    await page.goto(origin);
    await observer.goto(origin);
    await expect(
      page.getByRole("heading", { name: "Workspace", exact: true }),
    ).toBeVisible();
    expect(await page.locator(".main").innerText()).not.toMatch(
      /[\u3400-\u9fff]/,
    );
    await page.screenshot({ path: "test-results/language-english.png" });
    const response = await api.post(`/api/v1/machines/${machineId}/sessions`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: {
        title: "语言保留 Language probe",
        cwd: folder,
        cols: 80,
        rows: 24,
      },
    });
    sessionId = (await response.json()).data.sessionId;
    await page
      .locator(".session-card")
      .filter({ hasText: "Language probe" })
      .click();
    await expect(
      page.getByText("Connected · Input runs on your device", { exact: true }),
    ).toBeVisible();
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("export LANGUAGE_PROBE=alive\n");
    const connectedSockets = sockets;
    await page.getByRole("button", { name: "Language", exact: true }).click();
    await page.getByRole("button", { name: "简体中文", exact: true }).click();
    await expect(page.locator("html")).toHaveAttribute("lang", "zh-CN");
    await expect(observer.locator("html")).toHaveAttribute("lang", "zh-CN");
    await expect(
      page.getByText("已连接 · 输入在设备上执行", { exact: true }),
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { name: /语言保留 Language probe/ }),
    ).toBeVisible();
    expect(sockets).toBe(connectedSockets);
    await page.getByRole("button", { name: "界面语言", exact: true }).click();
    holdSync = true;
    await page.getByRole("button", { name: "English", exact: true }).click();
    // Locale text can change the available terminal height (29 -> 28 -> 29
    // rows in the failure trace). Force a geometry change as well so this test
    // always exercises the delayed-resync boundary, independent of font metrics.
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect.poll(() => !!releaseSync).toBe(true);
    await expect(
      page.getByRole("button", { name: "Terminal colors", exact: true }),
    ).toBeVisible();
    await page
      .getByRole("button", { name: "Terminal colors", exact: true })
      .click();
    await expect(
      page.getByRole("button", { name: "Classic light", exact: true }),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    const input = page.locator(".xterm-helper-textarea");
    await expect(
      page.getByText("Syncing terminal…", { exact: true }),
    ).toBeVisible();
    await expect(input).not.toHaveAttribute("readonly", "");
    await expect(input).toHaveAttribute("aria-readonly", "true");
    const beforeBlockedInput = inputFrames;
    await input.focus();
    await page.keyboard.type("export LANGUAGE_PROBE=must_not_replay\n");
    expect(inputFrames).toBe(beforeBlockedInput);
    holdSync = false;
    releaseSync!();
    // Translation/menu visibility is not proof that the new geometry is ready.
    // Wait for the actual lease and renderer boundary before sending the command.
    await expect(
      page.getByText("Connected · Input runs on your device", { exact: true }),
    ).toBeVisible();
    await expect(input).not.toHaveAttribute("readonly", "");
    await expect(input).toHaveAttribute("aria-readonly", "false");
    expect(inputFrames).toBe(beforeBlockedInput);
    await input.focus();
    await page.keyboard.type("printf 'LANG_%s\\n' \"$LANGUAGE_PROBE\"\n");
    await expect(page.locator(".xterm-rows")).toContainText("LANG_alive");
    expect(sockets).toBe(connectedSockets);
    await page.reload();
    await expect(
      page.getByRole("button", { name: "Language", exact: true }),
    ).toHaveAttribute("data-value", "en");
    await page.setViewportSize({ width: 320, height: 568 });
    await page.getByRole("button", { name: "Language", exact: true }).click();
    await expect(
      page.getByRole("button", { name: "Use device language", exact: true }),
    ).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      )
      .toBeTruthy();
    await page.screenshot({ path: "test-results/language-mobile.png" });
    await page
      .getByRole("button", { name: "Use device language", exact: true })
      .click();
    await expect(
      page.getByRole("button", { name: "Language", exact: true }),
    ).toHaveAttribute("data-value", "auto");
  } finally {
    await context.close();
    if (sessionId)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
  }
});

test("name limits agree across enrollment, create, rename and the browser", async ({
  browser,
}) => {
  const chinese = "中".repeat(120),
    emoji = "😀".repeat(120);
  const invalid = [
    "中".repeat(121),
    "😀".repeat(121),
    "a\n",
    "a\u0000b",
    "a\u0085b",
    "  ",
  ];
  const token = (
    await (
      await api.post("/api/v1/enrollments", { headers: headers(), data: {} })
    ).json()
  ).data.token;
  const anon = await requestFactory.newContext({ baseURL: origin });
  let enrolledId: string | undefined, sessionId: string | undefined;
  const context = await browser.newContext({
    locale: "zh-CN",
    storageState: await api.storageState(),
  });
  try {
    for (const name of invalid) {
      expect(
        (
          await anon.post("/api/v1/agent/enroll", {
            data: { enrollmentToken: token, name, os: "linux", arch: "x86_64" },
          })
        ).status(),
      ).toBe(422);
      expect(
        (
          await api.patch(`/api/v1/machines/${machineId}`, {
            headers: headers(),
            data: { name },
          })
        ).status(),
      ).toBe(422);
      expect(
        (
          await api.post(`/api/v1/machines/${machineId}/sessions`, {
            headers: { ...headers(), "Idempotency-Key": randomUUID() },
            data: { title: name, cwd: folder, cols: 80, rows: 24 },
          })
        ).status(),
      ).toBe(422);
    }
    const enrolled = await anon.post("/api/v1/agent/enroll", {
      data: {
        enrollmentToken: token,
        name: `　${chinese}　`,
        os: "linux",
        arch: "x86_64",
      },
    });
    expect(enrolled.ok()).toBeTruthy();
    enrolledId = (await enrolled.json()).data.machineId;
    const machines = (await (await api.get("/api/v1/machines")).json()).data
      .items;
    expect(machines.find((m: { id: string }) => m.id === enrolledId).name).toBe(
      chinese,
    );
    const created = await api.post(`/api/v1/machines/${machineId}/sessions`, {
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
      data: { title: `　${emoji}　`, cwd: folder, cols: 80, rows: 24 },
    });
    expect(created.ok()).toBeTruthy();
    const operation = (await created.json()).data;
    sessionId = operation.sessionId;
    await expect
      .poll(
        async () =>
          (
            await (
              await api.get(`/api/v1/operations/${operation.operationId}`)
            ).json()
          ).data.status,
      )
      .toBe("succeeded");
    const items = (
      await (await api.get(`/api/v1/machines/${machineId}/sessions`)).json()
    ).data.items;
    expect(items.find((s: { id: string }) => s.id === sessionId).title).toBe(
      emoji,
    );
    expect(
      (
        await api.patch(`/api/v1/sessions/${sessionId}`, {
          headers: headers(),
          data: { title: `　${chinese}　` },
        })
      ).ok(),
    ).toBeTruthy();
    for (const title of invalid)
      expect(
        (
          await api.patch(`/api/v1/sessions/${sessionId}`, {
            headers: headers(),
            data: { title },
          })
        ).status(),
      ).toBe(422);
    expect(
      (
        await api.patch(`/api/v1/machines/${machineId}`, {
          headers: headers(),
          data: { name: `　${emoji}　` },
        })
      ).ok(),
    ).toBeTruthy();
    expect(
      (
        await api.patch(`/api/v1/machines/${machineId}`, {
          headers: headers(),
          data: { name: "Test Mac" },
        })
      ).ok(),
    ).toBeTruthy();
    const page = await context.newPage();
    await page.goto(origin);
    await page.getByRole("button", { name: "在 Test Mac 新建终端" }).click();
    const input = page.getByLabel("终端名称");
    await input.fill(emoji);
    await expect(input).toHaveValue(emoji);
    expect(
      await input.evaluate((element: HTMLInputElement) =>
        element.checkValidity(),
      ),
    ).toBe(true);
    await input.fill(emoji + "😀");
    expect(
      await input.evaluate((element: HTMLInputElement) =>
        element.checkValidity(),
      ),
    ).toBe(false);
  } finally {
    await context.close();
    await anon.dispose();
    await api.patch(`/api/v1/machines/${machineId}`, {
      headers: headers(),
      data: { name: "Test Mac" },
    });
    if (sessionId)
      await api.post(`/api/v1/sessions/${sessionId}/close`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: {},
      });
    if (enrolledId)
      await api.post(`/api/v1/machines/${enrolledId}/revoke`, {
        headers: headers(),
        data: {},
      });
  }
});

test("authorization, CSRF, enrollment replay, and create idempotency", async () => {
  const anon = await requestFactory.newContext({ baseURL: origin });
  expect((await anon.get("/api/v1/machines")).status()).toBe(401);
  expect((await api.post("/api/v1/enrollments", { data: {} })).status()).toBe(
    403,
  );
  const token = (
    await (
      await api.post("/api/v1/enrollments", { headers: headers(), data: {} })
    ).json()
  ).data.token;
  const data = {
    enrollmentToken: token,
    name: "Replay probe",
    os: "test",
    arch: "test",
  };
  const results = await Promise.all([
    anon.post("/api/v1/agent/enroll", { data }),
    anon.post("/api/v1/agent/enroll", { data }),
  ]);
  expect(results.filter((r) => r.ok())).toHaveLength(1);
  expect(results.filter((r) => r.status() === 401)).toHaveLength(1);
  const key = randomUUID(),
    body = { title: "Idempotent", cwd: folder, cols: 80, rows: 24 };
  const createHeaders = { ...headers(), "Idempotency-Key": key };
  const first = await api.post(`/api/v1/machines/${machineId}/sessions`, {
    data: body,
    headers: createHeaders,
  });
  const again = await api.post(`/api/v1/machines/${machineId}/sessions`, {
    data: body,
    headers: createHeaders,
  });
  const a = (await first.json()).data,
    b = (await again.json()).data;
  expect(first.status()).toBe(202);
  expect(a.operationId).toBe(b.operationId);
  expect(a.sessionId).toBe(b.sessionId);
  expect(
    (
      await api.post(`/api/v1/machines/${machineId}/sessions`, {
        data: { ...body, title: "Different" },
        headers: createHeaders,
      })
    ).status(),
  ).toBe(409);
  await expect
    .poll(
      async () =>
        (await (await api.get(`/api/v1/operations/${a.operationId}`)).json())
          .data.status,
    )
    .toBe("succeeded");
  await anon.dispose();
});

for (const exitBeforeReply of [false, true]) {
  test(`close UI keeps acceptance separate from exit (exit first: ${exitBeforeReply})`, async ({
    page,
  }) => {
    const session = {
      id: "close-ui",
      outputTruncated: false,
      machineId: "close-machine",
      agentEpoch: "close-epoch",
      title: "Close UI probe",
      terminalTheme: null,
      cwd: "/tmp",
      shell: "sh",
      lifecycle: "running",
      cols: 80,
      rows: 24,
      exitCode: null,
      toolStatus: null,
    };
    let socket: import("@playwright/test").WebSocketRoute;
    let polls = 0;
    let inputs = 0;
    let transfer = 0;
    let ended = false;
    let streamId = "";
    let needsSnapshot = false;
    let revision = 0;
    const inventory = (lifecycle: string) => {
      ended = lifecycle === "exited";
      const value = JSON.stringify({
        type: "inventory.sync",
        payload: {
          machines: [
            {
              id: session.machineId,
              name: "Close machine",
              os: "linux",
              arch: "test",
              online: true,
              revoked: false,
              defaultCwd: "/tmp",
            },
          ],
          sessions: [
            {
              ...session,
              lifecycle,
              exitCode: lifecycle === "exited" ? 0 : null,
            },
          ],
        },
      });
      socket.send(
        JSON.stringify({
          type: "inventory.chunk",
          payload: {
            transferId: String(++transfer),
            index: 0,
            last: true,
            dataBase64: Buffer.from(value).toString("base64"),
          },
        }),
      );
    };
    await page.routeWebSocket("**/api/v1/ws/browser", (ws) => {
      socket = ws;
      inventory("running");
      ws.onMessage((raw) => {
        const command = JSON.parse(raw.toString());
        if (command.type === "terminal.attach") {
          streamId = command.payload.requestId;
          needsSnapshot = true;
          ws.send(
            JSON.stringify({
              type: "terminal.sync",
              payload: {
                sessionId: session.id,
                requestId: command.payload.requestId,
                streamId,
                epoch: session.agentEpoch,
                seq: "0",
                head: "0",
                revision: String(revision),
                cols: session.cols,
                rows: session.rows,
                reset: true,
              },
            }),
          );
        }
        if (command.type === "terminal.pull") {
          if (needsSnapshot) {
            needsSnapshot = false;
            ws.send(
              JSON.stringify({
                type: "terminal.snapshot",
                payload: {
                  sessionId: session.id,
                  streamId,
                  epoch: session.agentEpoch,
                  seq: "0",
                  index: 0,
                  first: true,
                  last: true,
                  dataBase64: "Y2xvc2UgdGVzdA==",
                },
              }),
            );
          } else if (ended) {
            ws.send(
              JSON.stringify({
                type: "terminal.ended",
                payload: {
                  sessionId: session.id,
                  streamId,
                  epoch: session.agentEpoch,
                  seq: "0",
                  complete: true,
                  available: true,
                  truncated: false,
                },
              }),
            );
          } else {
            ws.send(
              JSON.stringify({
                type: "terminal.output",
                payload: {
                  sessionId: session.id,
                  streamId,
                  epoch: session.agentEpoch,
                  from: "0",
                  seq: "0",
                  dataBase64: "",
                },
              }),
            );
          }
        }
        if (command.type === "terminal.resize") {
          session.cols = command.payload.cols;
          session.rows = command.payload.rows;
          revision++;
          ws.send(
            JSON.stringify({
              type: "terminal.resync",
              payload: {
                sessionId: session.id,
                streamId,
                reason: "resized",
              },
            }),
          );
        }
        if (command.type === "terminal.lease.claim")
          ws.send(
            JSON.stringify({
              type: "terminal.lease.changed",
              payload: {
                sessionId: session.id,
                streamId,
                leaseId: "lease",
                writable: true,
              },
            }),
          );
        if (command.type === "terminal.input") inputs++;
      });
    });
    await page.route("**/api/v1/**", async (route) => {
      const path = new URL(route.request().url()).pathname;
      let data: unknown;
      if (path.endsWith("/auth/csrf")) data = { csrfToken: "test" };
      else if (path.endsWith("/auth/me")) data = { username: "admin" };
      else if (path.endsWith("/close"))
        data = {
          operationId: "closing",
          sessionId: session.id,
          status: "pending",
        };
      else if (path.endsWith("/operations/closing")) {
        polls++;
        if (exitBeforeReply) {
          inventory("exited");
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
        data = {
          status: "accepted",
          sessionId: session.id,
          result: {
            session: { ...session, lifecycle: "terminating" },
            error: null,
          },
        };
      } else return route.fallback();
      await route.fulfill({ json: { data } });
    });
    await page.goto(origin);
    await page
      .locator(".session-card")
      .filter({ hasText: session.title })
      .click();
    await expect(page.getByText("已连接 · 输入在设备上执行")).toBeVisible();
    await page.getByRole("button", { name: "结束终端", exact: true }).click();
    await page.getByRole("button", { name: "确认结束", exact: true }).click();
    if (!exitBeforeReply) {
      await expect(page.locator(".page-heading .badge")).toHaveText("正在结束");
      await expect(page.getByText("正在结束 · 等待进程退出")).toBeVisible();
      await expect(
        page.getByRole("button", { name: "结束终端", exact: true }),
      ).toBeDisabled();
      await expect(
        page.getByRole("button", {
          name: "Ctrl+C",
          exact: true,
          includeHidden: true,
        }),
      ).toBeDisabled();
      await page.locator(".xterm-helper-textarea").focus();
      await page.keyboard.type("must not be written");
      expect(inputs).toBe(0);
      inventory("terminating");
      await expect(page.locator(".page-heading .badge")).toHaveText("正在结束");
      inventory("exited");
    }
    await expect(page.locator(".page-heading .badge")).toHaveText("已退出");
    await expect(page.getByText("终端已退出 · 最后输出已接收")).toBeVisible();
    await expect(page.locator(".xterm-rows")).toContainText("close test");
    await expect(
      page.getByRole("button", {
        name: "Ctrl+C",
        exact: true,
        includeHidden: true,
      }),
    ).toBeDisabled();
    await page.getByRole("button", { name: "关闭已结束的终端视图" }).click();
    await expect(page.locator(".terminal-page")).toHaveCount(0);
    await expect(
      page.locator(".session-card").filter({ hasText: session.title }),
    ).toHaveCount(0);
    await page.waitForTimeout(600);
    expect(polls).toBe(1);
    await expect(
      page.locator(".session-card").filter({ hasText: session.title }),
    ).toHaveCount(0);
    await expect(page.getByRole("alert")).toHaveCount(0);
  });
}

test("cross-user isolation, agent restart, close, and device revocation", async () => {
  const otherAdmin = spawnSync(
    serverBin,
    ["--database", database, "admin-create", "--username", "other"],
    { input: password },
  );
  expect(otherAdmin.status).toBe(0);
  const other = await requestFactory.newContext({ baseURL: origin });
  const otherCsrf = await login(other, "other");
  expect(
    (await (await other.get("/api/v1/machines")).json()).data.items,
  ).toEqual([]);
  expect(
    (await other.get(`/api/v1/machines/${machineId}/sessions`)).status(),
  ).toBe(404);
  expect(
    (
      await other.post(`/api/v1/machines/${machineId}/sessions`, {
        headers: {
          Origin: origin,
          "X-CSRF-Token": otherCsrf,
          "Idempotency-Key": randomUUID(),
        },
        data: { title: "Unauthorized", cwd: folder, cols: 80, rows: 24 },
      })
    ).status(),
  ).toBe(404);
  expect(
    (
      await other.patch(`/api/v1/machines/${machineId}`, {
        headers: { Origin: origin, "X-CSRF-Token": otherCsrf },
        data: { name: "Not my device" },
      })
    ).status(),
  ).toBe(404);
  const badOrigin = await api.get("/api/v1/ws/browser", {
    headers: {
      Origin: "https://untrusted.example",
      Connection: "Upgrade",
      Upgrade: "websocket",
      "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
      "Sec-WebSocket-Version": "13",
      "Sec-WebSocket-Protocol": "ergent.preview.v3",
    },
  });
  expect(badOrigin.status()).toBe(403);
  // This flow must also run by itself or after a Playwright worker restart.
  const restartProbe = (
    await (
      await api.post(`/api/v1/machines/${machineId}/sessions`, {
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
        data: { title: "Restart probe", cwd: folder, cols: 80, rows: 24 },
      })
    ).json()
  ).data;
  await expect
    .poll(
      async () =>
        (
          await (
            await api.get(`/api/v1/operations/${restartProbe.operationId}`)
          ).json()
        ).data.status,
    )
    .toBe("succeeded");
  const old = (
    await (await api.get(`/api/v1/machines/${machineId}/sessions`)).json()
  ).data.items;
  expect(
    old.some((s: { lifecycle: string }) => s.lifecycle === "running"),
  ).toBeTruthy();
  expect(
    (
      await other.patch(`/api/v1/sessions/${old[0].id}`, {
        headers: { Origin: origin, "X-CSRF-Token": otherCsrf },
        data: { title: "not yours", terminalTheme: "dark" },
      })
    ).status(),
  ).toBe(404);
  // Simulate a daemon crash; the new epoch must not pretend old PTYs survived.
  const exited = new Promise<void>((resolve) =>
    agent.once("exit", () => resolve()),
  );
  agent.kill("SIGKILL");
  await exited;
  agent = start(agentBin, ["--config", config, "run"], folder);
  await online();
  await expect
    .poll(async () =>
      (
        await (await api.get(`/api/v1/machines/${machineId}/sessions`)).json()
      ).data.items.every(
        (s: { lifecycle: string }) => s.lifecycle !== "running",
      ),
    )
    .toBeTruthy();
  const created = (
    await (
      await api.post(`/api/v1/machines/${machineId}/sessions`, {
        data: { title: "Close probe", cwd: folder, cols: 80, rows: 24 },
        headers: { ...headers(), "Idempotency-Key": randomUUID() },
      })
    ).json()
  ).data;
  await expect
    .poll(
      async () =>
        (
          await (
            await api.get(`/api/v1/operations/${created.operationId}`)
          ).json()
        ).data.status,
    )
    .toBe("succeeded");
  const closeKey = randomUUID();
  const closing = await api.post(
    `/api/v1/sessions/${created.sessionId}/close`,
    {
      data: {},
      headers: { ...headers(), "Idempotency-Key": closeKey },
    },
  );
  expect(closing.status()).toBe(202);
  const closeOperation = (await closing.json()).data;
  const repeatedClose = await api.post(
    `/api/v1/sessions/${created.sessionId}/close`,
    {
      data: {},
      headers: { ...headers(), "Idempotency-Key": closeKey },
    },
  );
  expect((await repeatedClose.json()).data.operationId).toBe(
    closeOperation.operationId,
  );
  await expect
    .poll(
      async () =>
        (
          await (
            await api.get(`/api/v1/operations/${closeOperation.operationId}`)
          ).json()
        ).data.status,
    )
    .toBe("accepted");
  await expect
    .poll(
      async () =>
        (
          await (await api.get(`/api/v1/machines/${machineId}/sessions`)).json()
        ).data.items.find((s: { id: string }) => s.id === created.sessionId)
          .lifecycle,
    )
    .toBe("exited");
  await stop(agent);
  await expect
    .poll(
      async () =>
        (await (await api.get("/api/v1/machines")).json()).data.items.find(
          (m: { id: string }) => m.id === machineId,
        ).online,
    )
    .toBe(false);
  const alreadyExited = await api.post(
    `/api/v1/sessions/${created.sessionId}/close`,
    {
      data: {},
      headers: { ...headers(), "Idempotency-Key": randomUUID() },
    },
  );
  expect(alreadyExited.status()).toBe(202);
  const noop = (await alreadyExited.json()).data;
  expect(noop.status).toBe("accepted");
  const confirmed = (
    await (await api.get(`/api/v1/operations/${noop.operationId}`)).json()
  ).data;
  expect(confirmed.status).toBe("accepted");
  expect(confirmed.result.session.lifecycle).toBe("exited");
  expect(
    (
      await api.post(`/api/v1/machines/${machineId}/revoke`, {
        data: {},
        headers: headers(),
      })
    ).ok(),
  ).toBeTruthy();
  const device = JSON.parse(readFileSync(config, "utf8"));
  const reconnect = await api.get("/api/v1/ws/agent", {
    headers: {
      Authorization: `Bearer ${device.secret}`,
      Connection: "Upgrade",
      Upgrade: "websocket",
      "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
      "Sec-WebSocket-Version": "13",
      "Sec-WebSocket-Protocol": "ergent.preview.v3",
    },
  });
  expect(reconnect.status()).toBe(401);
  await other.dispose();
});
