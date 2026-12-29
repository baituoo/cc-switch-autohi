import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import { CodexAutomationStatus } from "@/components/CodexAutomationStatus";
import zh from "@/i18n/locales/zh.json";
import { renderWithQueryClient } from "../utils/testQueryClient";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const i18n = createInstance();
const labels = zh.codexAutomation.overview;
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh",
    fallbackLng: false,
    resources: { zh: { translation: zh } },
    interpolation: { escapeValue: false },
  });
});
beforeEach(() => {
  invoke.mockReset();
});

const accounts = [
  { id: "default", login: "default@example.com" },
  { id: "current", login: "direct@example.com" },
  { id: "soon", login: "soon@example.com" },
];
const preview = () => ({
  current: "current",
  current_quota: {
    five_used: 10,
    week_used: 5,
    resets_at: Math.floor(Date.now() / 1000) + 123 * 60 + 30,
  },
  mode: "preview",
  target: {
    account: "soon",
    quota: {
      five_used: 0,
      week_used: 25,
      resets_at: Math.floor(Date.now() / 1000) + 21 * 60 + 30,
    },
  },
  issue: null,
  recovery_paused: false,
  batches: [],
});
const batch = {
  source: "default",
  target: "current",
  event: "recovering",
  live: true,
  at: 1799999900,
  wait_wake_at: null,
  titles: { "thread-111111": "修复导入流程" },
  recovery: [
    { thread_id: "thread-111111", state: "running", at: 1800000000 },
    { thread_id: "thread-222222", state: "queued", at: 1800000001 },
    {
      thread_id: "thread-333333",
      state: "network_failed",
      submitted: true,
      started: true,
      at: 1800000002,
    },
  ],
};
function open() {
  return renderWithQueryClient(
    <I18nextProvider i18n={i18n}>
      <CodexAutomationStatus accounts={accounts} />
    </I18nextProvider>,
  );
}

it("shows the direct account and the reset-aware preview without invoking quota or desktop commands", async () => {
  invoke.mockResolvedValue(preview());
  open();
  const region = screen.getByRole("region", { name: labels.title });
  await within(region).findByText("direct@example.com");
  expect(region).not.toHaveTextContent("default@example.com");
  expect(region).toHaveTextContent(labels.preview);
  expect(region).toHaveTextContent("soon@example.com");
  expect(region).toHaveTextContent("五小时剩余 100% · 周剩余 75%");
  const current = within(region).getByText(labels.current).parentElement;
  const target = within(region).getByText(labels.preview).parentElement;
  expect(current).toHaveTextContent("五小时剩余 90% · 周剩余 95%");
  expect(current).toHaveTextContent("2h03m 后刷新");
  expect(target).toHaveTextContent("21m 后刷新");
  expect(target).not.toHaveTextContent("2h03m");
  expect(region).toHaveTextContent(labels.policy);
  expect(region).toHaveTextContent(labels.empty);
  expect(invoke.mock.calls).toEqual([["codex_automation_status"]]);
});

it("explains why recovery is paused and identifies a failed current quota check", async () => {
  invoke.mockResolvedValue({
    ...preview(),
    current_quota: null,
    issue: "quota_failed",
    recovery_paused: true,
  });
  open();
  await screen.findByText(zh.codexAutomation.sessionsDisabled);
  expect(screen.getByRole("status")).toHaveTextContent(
    labels.current + " · " + zh.quota.failed,
  );
  expect(screen.queryByText(/2h03m/)).not.toBeInTheDocument();
});

it("refreshes after settings changes and replaces a preview with the confirmed selection", async () => {
  const next = preview();
  invoke.mockResolvedValueOnce(next).mockResolvedValue({
    ...next,
    mode: "selected",
    target: { ...next.target, account: "default" },
  });
  const { unmount } = open();
  await screen.findByText(labels.preview);
  fireEvent(window, new Event("codex-automation-updated"));
  await screen.findByText(labels.selected);
  expect(screen.getByText("default@example.com")).toBeInTheDocument();
  expect(screen.queryByText("soon@example.com")).not.toBeInTheDocument();
  expect(screen.queryByText(labels.policy)).not.toBeInTheDocument();
  unmount();
  fireEvent(window, new Event("codex-automation-updated"));
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("shows all live batches and ordered results including pending work and failure details", async () => {
  invoke.mockResolvedValue({
    ...preview(),
    batches: [
      { ...batch, wait_wake_at: Date.now() + 60000 },
      {
        ...batch,
        source: "soon",
        wait_wake_at: 0,
        titles: {},
        recovery: [
          { thread_id: "thread-444444", state: "writer_busy", at: 1800000003 },
        ],
      },
    ],
  });
  open();
  const queues = await screen.findAllByRole("region", { name: labels.queue });
  expect(queues).toHaveLength(2);
  expect(screen.queryByText(labels.empty)).not.toBeInTheDocument();
  expect(screen.getByText(/休眠任务预计最早/)).toBeInTheDocument();
  expect(
    screen.getByText(zh.codexAutomation.waitingForIdle),
  ).toBeInTheDocument();
  const rows = within(queues[0]).getAllByRole("listitem");
  expect(rows[0]).toHaveTextContent("修复导入流程");
  expect(rows[0]).toHaveTextContent(zh.codexAutomation.recovery.running);
  expect(rows[1]).toHaveTextContent("会话 222222");
  expect(rows[1]).toHaveTextContent(zh.codexAutomation.recovery.queued);
  expect(rows[2]).toHaveTextContent(zh.codexAutomation.started);
  expect(rows[2]).toHaveTextContent(zh.codexAutomation.recovery.network_failed);
  expect(queues[1]).toHaveTextContent(zh.codexAutomation.recovery.writer_busy);
});

it("distinguishes a previous failure from live work and keeps removed accounts private", async () => {
  invoke.mockResolvedValue({
    ...preview(),
    mode: "noCandidates",
    target: null,
    issue: "identity",
    batches: [
      {
        ...batch,
        live: false,
        source: "old-private-id",
        event: "restart_failed",
        recovery: [],
      },
    ],
  });
  open();
  await screen.findByText(labels.latest);
  expect(screen.getByText(labels.noCandidates)).toBeInTheDocument();
  expect(screen.getByText(labels.identity)).toBeInTheDocument();
  expect(screen.getByText(labels.unknownAccount)).toBeInTheDocument();
  expect(
    screen.getByText(zh.codexAutomation.event.restart_failed),
  ).toBeInTheDocument();
  expect(screen.getByText(labels.empty)).toBeInTheDocument();
  expect(screen.queryByText(/old-private-id/)).not.toBeInTheDocument();
  expect(screen.queryByText(labels.active)).not.toBeInTheDocument();
});

it.each([
  "checking",
  "off",
  "reauth",
  "unmanaged",
  "exhausted",
  "unknown",
] as const)("does not invent a target when the mode is %s", async (mode) => {
  invoke.mockResolvedValue({
    ...preview(),
    current: mode === "unmanaged" ? null : "current",
    mode,
    target: null,
  });
  open();
  await screen.findByText(labels[mode]);
  expect(screen.queryByText("soon@example.com")).not.toBeInTheDocument();
  expect(screen.queryByText(labels.policy)).not.toBeInTheDocument();
});

it("handles read errors with a local retry and hides the panel when Codex is disabled", async () => {
  invoke
    .mockRejectedValueOnce(new Error("internal"))
    .mockResolvedValueOnce(null);
  open();
  const retry = await screen.findByRole("button", { name: zh.common.retry });
  expect(screen.getByText(zh.codexAutomation.retrying)).toBeInTheDocument();
  fireEvent.click(retry);
  await waitFor(() =>
    expect(
      screen.queryByRole("region", { name: labels.title }),
    ).not.toBeInTheDocument(),
  );
  expect(invoke.mock.calls).toEqual([
    ["codex_automation_status"],
    ["codex_automation_status"],
  ]);
});
