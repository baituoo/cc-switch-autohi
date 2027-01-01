import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createInstance } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import en from "@/i18n/locales/en.json";
import zh from "@/i18n/locales/zh.json";
import CodexOauthAccountQuota from "@/components/CodexOauthAccountQuota";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@/lib/query/subscription", () => ({
  useCodexOauthQuotaByAccountId: () => ({}),
}));
vi.mock("@/components/quota/useQuotaDisplay", () => ({
  useQuotaDisplay: () => ({}),
}));
vi.mock("@/components/settings/auth/AccountQuota", () => ({
  AccountQuotaColumn: () => null,
  subscriptionQuotaState: () => ({}),
}));
vi.mock("@/components/shell/AppPageHeader", () => ({
  ModalDragStrip: () => null,
}));

const testI18n = createInstance();
beforeAll(async () => {
  await testI18n.use(initReactI18next).init({
    lng: "zh",
    fallbackLng: false,
    resources: { zh: { translation: zh }, en: { translation: en } },
    interpolation: { escapeValue: false },
  });
});
beforeEach(async () => {
  await testI18n.changeLanguage("zh");
});
const defaults = {
  enabled: false,
  prompt: "hi",
  model: "",
  effort: "",
  conversation: "",
  send_once: false,
  switch_when_idle: false,
  rotate: false,
  restart: false,
  proceed: false,
  resume: "",
  auto_resume: false,
  resume_prompt: "继续",
};
const a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const b = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const accounts = [
  { id: "one", login: "first" },
  { id: "two", login: "second" },
  { id: "three", login: "third" },
];
async function open(getStatus: () => object = () => ({})) {
  const user = userEvent.setup();
  const saved = new Map<string, typeof defaults>();
  invoke.mockReset().mockImplementation(async (cmd, p) => {
    if (cmd === "codex_timer_models")
      return [
        { id: "model-a", levels: ["low", "high"] },
        { id: "model-b", levels: ["medium"] },
      ];
    if (cmd === "codex_timer_threads")
      return [
        { id: a, name: "编辑器", updated: 1765485555 },
        { id: b, name: "项目", updated: 1765485555 },
      ];
    if (cmd === "codex_hi_timer_batch") {
      return Object.fromEntries(
        p.accountIds.map((id: string) => {
          const options = { ...(saved.get(id) || defaults), ...p.options };
          saved.set(id, options);
          return [id, { due: 0, status: "", options }];
        }),
      );
    }
    return {
      due: 0,
      status: "",
      options: p.options || saved.get(p.accountId) || defaults,
      ...getStatus(),
    };
  });
  render(
    <I18nextProvider i18n={testI18n}>
      {accounts.map(({ id, login }) => (
        <CodexOauthAccountQuota
          key={id}
          accountId={id}
          login={login}
          accounts={accounts}
        />
      ))}
    </I18nextProvider>,
  );
  const edit = screen.getByRole("button", { name: /first/ });
  await waitFor(() => expect(edit).toBeEnabled());
  await user.click(edit);
  // Both tabs offer batch settings once the account's choices have loaded.
  await screen.findByRole("button", {
    name: testI18n.t("codexAutomation.openBatch"),
  });
  return user;
}

it("keeps a saved target when sessions are off without querying local threads", async () => {
  const options = { ...defaults, enabled: true, conversation: a };
  const user = await open(() => ({ sessions_enabled: false, options }));
  expect(
    screen.getByText(testI18n.t("codexAutomation.sessionsDisabled")),
  ).toBeVisible();
  expect(
    invoke.mock.calls.some(([name]) => name === "codex_timer_threads"),
  ).toBe(false);
  await user.click(
    screen.getByRole("button", { name: testI18n.t("codexAutomation.save") }),
  );
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      "codex_hi_timer",
      expect.objectContaining({
        accountId: "one",
        options: expect.objectContaining({ conversation: a, enabled: true }),
      }),
    ),
  );
});

it("uses the active language for automation, recovery and batch settings without changing the prompt", async () => {
  await testI18n.changeLanguage("en");
  const user = await open(() => ({
    status: "partial",
    last_event: "partial",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      auto_resume: true,
      proceed: true,
    },
    recovery: [{ thread_id: a, state: "queue_busy", at: 1765485555 }],
  }));
  expect(
    screen.getByLabelText("Automation settings for first"),
  ).toHaveTextContent("Auto-switch");
  expect(screen.getByText(en.codexAutomation.event.partial)).toBeVisible();
  expect(
    screen.getByRole("region", { name: "Latest recovery" }),
  ).toHaveTextContent("Message already queued. Skipped.");
  expect(
    screen.getByRole("textbox", { name: "Follow-up instruction" }),
  ).toHaveValue(defaults.resume_prompt);
  await user.click(screen.getByRole("button", { name: "Apply to accounts" }));
  await user.click(screen.getByRole("button", { name: "Select all" }));
  expect(screen.getByText("Selected 3 of 3")).toBeVisible();
  expect(
    screen.getByRole("region", { name: "Preview changes" }),
  ).toHaveTextContent(defaults.resume_prompt);
  await act(async () => {
    await testI18n.changeLanguage("zh");
  });
  expect(screen.getByText("已选 3 / 3")).toBeVisible();
});

it("waits for a slow status read and stops polling when the account row disappears", async () => {
  vi.useFakeTimers();
  try {
    const timer = { due: 0, status: "armed", options: defaults };
    let resolveRead!: (value: typeof timer) => void;
    const pending = new Promise<typeof timer>((resolve) => {
      resolveRead = resolve;
    });
    invoke.mockReset().mockReturnValueOnce(pending).mockResolvedValue(timer);
    const view = render(
      <I18nextProvider i18n={testI18n}>
        <CodexOauthAccountQuota accountId="one" login="first" />
      </I18nextProvider>,
    );
    const advance = (ms: number) =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
      });
    await advance(45_000);
    expect(invoke).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolveRead(timer);
      await pending;
    });
    await advance(14_999);
    expect(invoke).toHaveBeenCalledTimes(1);
    await advance(1);
    expect(invoke).toHaveBeenCalledTimes(2);
    view.unmount();
    await advance(30_000);
    expect(invoke).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

it("does not restart a removed account's polling if its request finishes late", async () => {
  vi.useFakeTimers();
  try {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => {
      finish = resolve;
    });
    invoke.mockReset().mockReturnValueOnce(pending);
    const view = render(
      <I18nextProvider i18n={testI18n}>
        <CodexOauthAccountQuota accountId="one" login="first" />
      </I18nextProvider>,
    );
    expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
      accountId: "one",
      options: null,
    });
    view.unmount();
    finish();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(invoke).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
  }
});

it("keeps model and effort selection for temporary messages", async () => {
  const user = await open();
  expect(screen.getByRole("option", { name: "model-a" })).toBeInTheDocument();
  const [, model, effort] = screen.getAllByRole("combobox");
  expect(effort).toBeDisabled();
  expect(screen.queryByRole("switch", { name: "仅发送一次" })).toBeNull();
  await user.selectOptions(model, "model-a");
  await user.selectOptions(effort, "high");
  await user.selectOptions(model, "model-b");
  expect(effort).toHaveValue("");
  expect(screen.queryByRole("option", { name: /high/ })).toBeNull();
  await user.selectOptions(effort, "medium");
  await user.click(screen.getByRole("switch", { name: /刷新/ }));
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      enabled: true,
      conversation: "",
      model: "model-b",
      effort: "medium",
    },
  });
});
it("offers idle switching only for a selected conversation and respects opting out", async () => {
  const options = {
    ...defaults,
    enabled: true,
    rotate: true,
    restart: true,
    auto_resume: true,
  };
  const user = await open(() => ({ options }));
  expect(
    screen.queryByRole("switch", { name: "空闲时切到此账号" }),
  ).not.toBeInTheDocument();
  await user.selectOptions(screen.getAllByRole("combobox")[0], a);
  const toggle = screen.getByRole("switch", { name: "空闲时切到此账号" });
  expect(toggle).toBeChecked();
  expect(toggle).toHaveAccessibleDescription(/当前账号需允许重启.*默认账号/);
  await user.click(toggle);
  expect(toggle).toHaveAccessibleDescription(/已登录此账号/);
  await user.selectOptions(screen.getByRole("combobox"), b);
  expect(toggle).not.toBeChecked();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: { ...options, conversation: b, switch_when_idle: false },
  });
});

it("saves a scheduled account switch separately from a quota-recovery follow-up", async () => {
  const options = {
    ...defaults,
    enabled: true,
    rotate: true,
    restart: true,
    auto_resume: true,
    conversation: a,
    send_once: true,
    prompt: "指定内容",
  };
  const user = await open(() => ({ options }));
  await user.click(screen.getByRole("switch", { name: "空闲时切到此账号" }));
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: { ...options, switch_when_idle: true },
  });
});

it.each([
  "waiting_idle",
  "switch_waiting",
  "switch_blocked",
  "idle_unknown",
  "timed_switching",
] as const)(
  "shows %s in schedule details even if there is an earlier recovery result",
  async (state) => {
    const options = {
      ...defaults,
      enabled: true,
      rotate: true,
      restart: true,
      auto_resume: true,
      conversation: a,
      switch_when_idle: true,
    };
    await open(() => ({
      options,
      status: state,
      last_event: "partial",
      last_at: 100,
      scheduled: { thread_id: a, state, at: 110 },
    }));
    expect(
      screen.getByRole("switch", { name: "空闲时切到此账号" }),
    ).toBeChecked();
    const summary =
      state === "waiting_idle"
        ? zh.codexAutomation.waiting
        : zh.codexAutomation.status[state];
    expect(screen.getAllByText(summary)).toHaveLength(3);
    expect(screen.getByText(zh.codexAutomation.recovery[state])).toBeVisible();
    expect(screen.queryByText("已提交")).not.toBeInTheDocument();
  },
);

it("saves one scheduled desktop message without touching the switch follow-up", async () => {
  const user = await open();
  await user.selectOptions(screen.getAllByRole("combobox")[0], a);
  expect(screen.getAllByRole("combobox")).toHaveLength(1);
  expect(screen.getByText(zh.codexAutomation.threadHint)).toHaveTextContent(
    /Codex 桌面端.*模型、思考强度和权限/,
  );
  const once = screen.getByRole("switch", { name: "仅发送一次" });
  expect(once).not.toBeChecked();
  expect(once).toHaveAccessibleDescription(/启动后.*下一轮.*hi/);
  await user.click(once);
  await user.click(screen.getByRole("switch", { name: /刷新/ }));
  const prompt = screen.getByRole("textbox", { name: "发送内容" });
  await user.clear(prompt);
  await user.type(prompt, "自定义任务");
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      enabled: true,
      conversation: a,
      send_once: true,
      prompt: "自定义任务",
    },
  });
});

it("does not require an old CLI model or force one-shot mode for saved desktop targets", async () => {
  const options = {
    ...defaults,
    enabled: true,
    conversation: a,
    model: "missing",
    effort: "obsolete",
  };
  const user = await open(() => ({ options, send_revision: 4 }));
  expect(invoke.mock.calls.some(([cmd]) => cmd === "codex_timer_models")).toBe(
    false,
  );
  expect(screen.getByRole("switch", { name: "仅发送一次" })).not.toBeChecked();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options,
    expected: { account: "one", revision: 4 },
  });
});

it("clears one-shot mode and replaces its instruction when returning to temporary hi", async () => {
  const options = {
    ...defaults,
    enabled: true,
    conversation: a,
    send_once: true,
    switch_when_idle: true,
    prompt: "做任务",
  };
  const user = await open(() => ({ options }));
  await user.selectOptions(screen.getByRole("combobox"), "");
  expect(screen.queryByRole("switch", { name: "仅发送一次" })).toBeNull();
  expect(
    await screen.findByRole("option", { name: "model-a" }),
  ).toBeInTheDocument();
  expect(screen.getByRole("textbox", { name: "发送内容" })).toHaveValue("hi");
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: { ...defaults, enabled: true },
  });
});

it("previews and applies one-shot desktop settings only to selected accounts", async () => {
  const options = {
    ...defaults,
    enabled: true,
    conversation: a,
    send_once: true,
    switch_when_idle: true,
    model: "old-cli-model",
    prompt: "执行一次",
  };
  const user = await open(() => ({ options }));
  await user.click(screen.getByText("批量应用"));
  const preview = screen.getByRole("region", { name: "覆盖预览" });
  expect(preview).toHaveTextContent("仅发送一次");
  expect(preview).toHaveTextContent("空闲时切到此账号");
  expect(preview).toHaveTextContent("沿用桌面会话设置");
  expect(preview).not.toHaveTextContent("old-cli-model");
  await user.click(screen.getByRole("checkbox", { name: "second" }));
  await user.click(screen.getByText("应用到 1 个账号"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer_batch", {
    accountIds: ["two"],
    scope: "send",
    options: {
      enabled: true,
      conversation: a,
      send_once: true,
      switch_when_idle: true,
      model: "old-cli-model",
      effort: "",
      prompt: "执行一次",
    },
  });
});

it("shows separate desktop delivery evidence and refreshes a consumed one-shot without losing switch edits", async () => {
  const before = {
    ...defaults,
    enabled: true,
    conversation: a,
    send_once: true,
    prompt: "做任务",
  };
  let done = false;
  const user = await open(() => ({
    options: done ? { ...defaults, enabled: true } : before,
    send_revision: done ? 1 : 0,
    scheduled: {
      thread_id: a,
      state: done ? "running" : "submitted",
      at: 1765485555,
      submitted: true,
      started: done,
    },
    recovery: [{ thread_id: b, state: "aborted", at: 1765485554 }],
  }));
  expect(
    screen.getByRole("region", { name: zh.codexAutomation.lastScheduled }),
  ).toHaveTextContent(zh.codexAutomation.recovery.submitted);
  expect(screen.queryByText(zh.codexAutomation.recovery.aborted)).toBeNull();
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  done = true;
  await user.click(screen.getByRole("button", { name: "定时发送" }));
  await waitFor(
    () =>
      expect(screen.getByRole("textbox", { name: "发送内容" })).toHaveValue(
        "hi",
      ),
    { timeout: 5000 },
  );
  expect(screen.queryByRole("switch", { name: "仅发送一次" })).toBeNull();
  expect(
    screen.getByRole("region", { name: zh.codexAutomation.lastScheduled }),
  ).toHaveTextContent(zh.codexAutomation.recovery.running);
  expect(
    await screen.findByRole("option", { name: "model-a" }),
  ).toBeInTheDocument();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    expected: { account: "one", revision: 1 },
    options: {
      ...defaults,
      enabled: true,
      rotate: true,
      restart: true,
      auto_resume: true,
      proceed: true,
    },
  });
}, 10000);

it("requires a specific recovery target and permits rotation without auto hi", async () => {
  const user = await open();
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  await user.click(screen.getByRole("radio", { name: "指定会话" }));
  await user.click(screen.getByText("保存设置"));
  expect(await screen.findByRole("alert")).toHaveTextContent("请选择");
  await user.selectOptions(screen.getByRole("combobox"), b);
  expect(screen.getByRole("switch", { name: /上一轮/ })).toBeChecked();
  expect(screen.getByText(/将指令加入原会话队列/)).toHaveTextContent(
    /Codex 桌面端执行/,
  );
  expect(screen.getByText(/所选会话的上下文/)).toHaveTextContent(
    /沿用桌面会话的模型、权限和工具/,
  );
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      resume: b,
      proceed: true,
    },
  });
});
it("cancel never persists changes", async () => {
  const user = await open();
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  await user.click(screen.getByRole("button", { name: "取消" }));
  expect(invoke.mock.calls.some(([, p]) => p?.options)).toBe(false);
});

it("copies only send options to selected rows and refreshes them immediately", async () => {
  const user = await open();
  await user.click(screen.getByRole("switch", { name: /刷新/ }));
  await user.click(screen.getByRole("button", { name: "批量应用" }));
  expect(screen.queryByText(/原会话队列/)).toBeNull();
  expect(screen.getByRole("combobox", { name: /应用范围/ })).toHaveValue(
    "send",
  );
  expect(screen.getByText("应用到 0 个账号")).toBeDisabled();
  await user.click(screen.getByText("全选"));
  expect(screen.getByText("已选 3 / 3")).toBeVisible();
  await user.click(screen.getByText("清空"));
  expect(screen.getByText("应用到 0 个账号")).toBeDisabled();
  await user.click(screen.getByRole("checkbox", { name: "second" }));
  await user.click(screen.getByRole("checkbox", { name: "third" }));
  expect(screen.getByText(/当前编辑账号保持不变/)).toBeVisible();
  await user.click(screen.getByText("应用到 2 个账号"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer_batch", {
    accountIds: ["two", "three"],
    scope: "send",
    options: {
      enabled: true,
      prompt: "hi",
      model: "",
      effort: "",
      conversation: "",
      send_once: false,
      switch_when_idle: false,
    },
  });
  expect(screen.getByRole("button", { name: /first/ })).toHaveTextContent(
    "自动化",
  );
  for (const login of ["second", "third"]) {
    expect(
      screen.getByRole("button", { name: "自动化设置 " + login }),
    ).toHaveTextContent("自动发送");
  }
  expect(invoke.mock.calls.filter(([, p]) => p?.options)).toHaveLength(1);
});

it("applies only the switch page, ignoring an unavailable send model", async () => {
  const user = await editAuto(() => ({
    options: { ...defaults, enabled: true, model: "unavailable" },
  }));
  await user.click(screen.getByRole("button", { name: "批量应用" }));
  expect(screen.getByRole("combobox")).toHaveValue("switch");
  await user.click(screen.getByText("全选"));
  await user.click(screen.getByText("应用到 3 个账号"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer_batch", {
    accountIds: ["one", "two", "three"],
    scope: "switch",
    options: {
      rotate: true,
      restart: true,
      proceed: true,
      resume: "",
      auto_resume: true,
      resume_prompt: "继续",
    },
  });
});

it("does not validate or copy incomplete restart options for send-only batches", async () => {
  const user = await open();
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  await user.click(screen.getByRole("radio", { name: "指定会话" }));
  await user.click(screen.getByText("批量应用"));
  await user.click(screen.getByRole("checkbox", { name: /当前编辑/ }));
  await user.selectOptions(screen.getByRole("combobox"), "all");
  await user.click(screen.getByText("应用到 1 个账号"));
  expect(screen.getByRole("alert")).toHaveTextContent("请选择切号后恢复");
  expect(invoke.mock.calls.some(([, p]) => p?.options)).toBe(false);
  await user.selectOptions(screen.getByRole("combobox"), "send");
  await user.click(screen.getByText("应用到 1 个账号"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer_batch", {
    accountIds: ["one"],
    scope: "send",
    options: {
      enabled: false,
      prompt: "hi",
      model: "",
      effort: "",
      conversation: "",
      send_once: false,
      switch_when_idle: false,
    },
  });
});

it("keeps all settings, scope, and targets when a batch request fails", async () => {
  const user = await editAuto();
  await user.type(screen.getByRole("textbox", { name: "续发指令" }), "工作");
  await user.click(screen.getByText("批量应用"));
  await user.selectOptions(screen.getByRole("combobox"), "all");
  await user.click(screen.getByText("全选"));
  expect(screen.getByText("继续工作")).toBeVisible();
  const preview = screen.getByRole("region", { name: "覆盖预览" });
  expect(preview).toHaveTextContent(/仅由 Codex 桌面端执行.*不会在后台补发/);
  expect(preview).toHaveTextContent(/模型、权限和工具.*消耗其额度/);
  expect(preview).not.toHaveTextContent("只读");
  invoke.mockRejectedValueOnce("账号正在执行任务");
  await user.click(screen.getByText("应用到 3 个账号"));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "账号正在执行任务",
  );
  expect(screen.getByRole("combobox")).toHaveValue("all");
  expect(screen.getByText("已选 3 / 3")).toBeVisible();
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer_batch", {
    accountIds: ["one", "two", "three"],
    scope: "all",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      proceed: true,
      auto_resume: true,
      resume_prompt: "继续工作",
    },
  });
  await user.click(screen.getByText("返回编辑"));
  expect(screen.getByRole("textbox", { name: "续发指令" })).toHaveValue(
    "继续工作",
  );
  await user.click(screen.getByText("取消"));
  expect(invoke.mock.calls.filter(([, p]) => p?.options)).toHaveLength(1);
});

async function editAuto(getStatus?: () => object) {
  const user = await open(getStatus);
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  expect(screen.getByRole("switch", { name: /重启/ })).toBeChecked();
  expect(screen.getByRole("radio", { name: "自动识别" })).toBeChecked();
  expect(screen.getByRole("switch", { name: "自动续发指令" })).toBeChecked();
  return user;
}

it("preselects desktop restart, auto detection and 继续 on the first switch click, but only persists on Save", async () => {
  const user = await editAuto();
  expect(screen.getByRole("textbox", { name: "续发指令" })).toHaveValue("继续");
  expect(screen.queryByRole("combobox")).toBeNull();
  expect(invoke.mock.calls.some(([, params]) => params?.options)).toBe(false);
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      auto_resume: true,
      proceed: true,
    },
  });
});

it("lets users override the preset and keeps draft choices across toggles", async () => {
  const user = await editAuto(() => ({
    options: { ...defaults, resume_prompt: "检查后再继续", resume: b },
  }));
  expect(screen.getByRole("textbox", { name: "续发指令" })).toHaveValue(
    "检查后再继续",
  );
  await user.click(screen.getByRole("radio", { name: "指定会话" }));
  expect(screen.getByRole("combobox")).toHaveValue(b);
  await user.click(screen.getByRole("switch", { name: /上一轮/ }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  expect(screen.getByRole("radio", { name: "指定会话" })).toBeChecked();
  expect(screen.getByRole("switch", { name: /上一轮/ })).not.toBeChecked();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      auto_resume: false,
      proceed: false,
      resume: b,
      resume_prompt: "检查后再继续",
    },
  });
});

it("leaves a saved rotate-only configuration untouched", async () => {
  const options = { ...defaults, rotate: true };
  const user = await open(() => ({ options }));
  expect(screen.getByRole("switch", { name: /重启/ })).not.toBeChecked();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options,
  });
});

it("does not enable restart or submission when Sessions is off", async () => {
  const user = await open(() => ({ sessions_enabled: false }));
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  await user.click(screen.getByRole("switch", { name: /参与/ }));
  expect(screen.getByRole("switch", { name: /重启/ })).toBeDisabled();
  expect(screen.queryByRole("textbox", { name: "续发指令" })).toBeNull();
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: { ...defaults, rotate: true },
  });
});

it("enables automatic detection without a selected thread or automatic submission", async () => {
  const user = await editAuto();
  await user.click(screen.getByRole("switch", { name: "自动续发指令" }));
  expect(screen.queryByRole("combobox")).toBeNull();
  expect(screen.getByText(/本机所有账号/)).toHaveTextContent(/不发送消息/);
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: { ...defaults, rotate: true, restart: true, auto_resume: true },
  });
});

it("keeps the custom recovery message separate from scheduled sends and preserves the manual selection", async () => {
  const user = await editAuto();
  await user.click(screen.getByRole("radio", { name: "指定会话" }));
  await user.selectOptions(screen.getByRole("combobox"), b);
  await user.click(screen.getByRole("radio", { name: "自动识别" }));
  expect(screen.getByText(/将指令加入原会话队列/)).toHaveTextContent(
    /打开 Codex 桌面端执行.*不会在后台补发/,
  );
  expect(screen.getByText(/沿用桌面会话的模型、权限和工具/)).toHaveTextContent(
    /可能修改文件.*新账号并消耗其额度/,
  );
  expect(screen.queryByText(/只读/)).toBeNull();
  expect(screen.getAllByRole("radio")).toHaveLength(2);
  expect(screen.getByText(/本机所有账号/)).toHaveTextContent(/已有新消息/);
  const prompt = screen.getByRole("textbox", { name: "续发指令" });
  expect(prompt).toHaveValue("继续");
  await user.clear(prompt);
  await user.type(prompt, "  继续检查进度  ");
  await user.click(screen.getByText("保存设置"));
  expect(invoke).toHaveBeenCalledWith("codex_hi_timer", {
    accountId: "one",
    options: {
      ...defaults,
      rotate: true,
      restart: true,
      auto_resume: true,
      proceed: true,
      resume: b,
      resume_prompt: "继续检查进度",
    },
  });
});

it("distinguishes a busy writer from failure to reopen after submission", async () => {
  let event = "restoring";
  const user = await editAuto(() => ({
    status: event,
    last_event: event,
    recovery: [
      {
        thread_id: a,
        state: "completed",
        at: 1765485555,
        submitted: true,
        started: true,
      },
      { thread_id: b, state: "writer_busy", at: 1765485556 },
    ],
  }));
  expect(screen.getByText("正在重新打开桌面端")).toBeVisible();
  event = "open_failed";
  await user.click(screen.getByRole("button", { name: "定时发送" }));
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  expect(
    await screen.findByText(/未能确认桌面窗口，指令可能已发送/),
  ).toBeVisible();
  const results = within(screen.getByRole("region", { name: "最近一次恢复" }));
  const rows = results.getAllByRole("listitem");
  expect(rows[0]).toHaveTextContent(/编辑器.*已完成/);
  expect(rows[1]).toHaveTextContent(/项目.*其他窗口或进程占用，未续发/);
});

it("distinguishes failed, deferred and withdrawn desktop instructions without claiming execution", async () => {
  await editAuto(() => ({
    status: "desktop_busy",
    last_event: "desktop_busy",
    recovery: [
      "desktop_busy",
      "queue_failed",
      "queue_busy",
      "queue_pending",
      "withdrawn",
      "open_failed",
    ].map((state) => ({ thread_id: state, state, at: 1765485555 })),
  }));
  expect(screen.getByText(/桌面端有任务运行或仍未退出/)).toBeVisible();
  const results = screen.getByRole("region", { name: "最近一次恢复" });
  expect(results).toHaveTextContent(/桌面端忙碌或未退出/);
  expect(results).toHaveTextContent(/不支持排队或拒绝/);
  expect(results).toHaveTextContent(/已有消息排队，已跳过/);
  expect(results).toHaveTextContent(/未能确认队列状态/);
  expect(results).toHaveTextContent(/桌面端未接收，已撤回/);
  expect(results).toHaveTextContent(/未能打开桌面会话/);
  expect(results).not.toHaveTextContent(/已完成|已启动|已提交/);
});

it("shows a future wake time while waiting, without implying a restart", async () => {
  const wake = Date.now() + 147000;
  await editAuto(() => ({
    status: "recovering",
    last_event: "recovering",
    wait_wake_at: wake,
  }));
  const time = new Date(wake).toLocaleTimeString("zh", { hour12: false });
  expect(screen.getByText(/预计最早于/)).toHaveTextContent(time);
  expect(screen.queryByText("正在按顺序恢复会话")).not.toBeInTheDocument();
});

it.each([0, 1])(
  "falls back to an idle recheck for wake time %s",
  async (wake) => {
    await editAuto(() => ({
      status: "recovering",
      last_event: "recovering",
      wait_wake_at: wake,
    }));
    expect(screen.getByText(/正在复查桌面任务/)).toBeVisible();
    expect(screen.queryByText(/预计最早于/)).not.toBeInTheDocument();
  },
);

it("separates desktop queue submission from confirmed task start", async () => {
  await editAuto(() => ({
    recovery: [
      { thread_id: a, state: "submitted", at: 1765485555, submitted: true },
      {
        thread_id: b,
        state: "running",
        at: 1765485556,
        submitted: true,
        started: true,
      },
    ],
  }));
  const results = within(screen.getByRole("region", { name: "最近一次恢复" }));
  const [queued, running] = results.getAllByRole("listitem");
  expect(queued).toHaveTextContent("已排队，等待桌面端启动");
  expect(queued).not.toHaveTextContent(/已启动|已完成/);
  expect(running).toHaveTextContent("桌面任务已启动");
});

it("rejects empty prompts and counts Unicode code points for the recovery limit", async () => {
  const user = await editAuto();
  const prompt = screen.getByRole("textbox", { name: "续发指令" });
  const save = screen.getByText("保存设置");
  fireEvent.change(prompt, { target: { value: "   " } });
  await user.click(save);
  expect(await screen.findByRole("alert")).toHaveTextContent("请输入续发指令");
  const limit = "𠮷".repeat(2000);
  fireEvent.change(prompt, { target: { value: limit + "一" } });
  await user.click(save);
  expect(await screen.findByRole("alert")).toHaveTextContent("2000");
  expect(invoke.mock.calls.some(([, p]) => p?.options)).toBe(false);
  fireEvent.change(prompt, { target: { value: limit } });
  await user.click(save);
  expect(
    invoke.mock.calls.some(([, p]) => p?.options?.resume_prompt === limit),
  ).toBe(true);
});

it("refreshes evidence and skip reasons per thread without losing the draft", async () => {
  let state = "queued";
  const user = await editAuto(() => ({
    recovery: [
      {
        thread_id: a,
        state,
        at: 1765485555,
        submitted: state !== "queued",
        started: state !== "queued",
      },
      { thread_id: b, state: "changed", at: 1765485556 },
      {
        thread_id: "unknown-thread-123456",
        state: "unconfirmed",
        at: 1765485557,
      },
    ],
  }));
  const results = within(screen.getByRole("region", { name: "最近一次恢复" }));
  const rows = results.getAllByRole("listitem");
  expect(rows).toHaveLength(3);
  expect(rows[0]).toHaveTextContent(/编辑器.*等待恢复/);
  expect(rows[1]).toHaveTextContent(/项目.*已跳过/);
  expect(rows[2]).toHaveTextContent(/会话 123456.*无法确认提交结果/);
  const prompt = screen.getByRole("textbox", { name: "续发指令" });
  await user.type(prompt, "检查");
  state = "turn_failed";
  await user.click(screen.getByRole("button", { name: "定时发送" }));
  await user.click(screen.getByRole("button", { name: "切号与恢复" }));
  expect(
    await screen.findByText("已提交 · 已启动 · 任务执行失败"),
  ).toBeVisible();
  expect(screen.getByRole("textbox", { name: "续发指令" })).toHaveValue(
    "继续检查",
  );
});
