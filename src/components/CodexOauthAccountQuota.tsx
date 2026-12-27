import { invoke } from "@tauri-apps/api/core";
import React from "react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { useCodexOauthQuotaByAccountId } from "@/lib/query/subscription";
import {
  AccountQuotaColumn,
  subscriptionQuotaState,
} from "@/components/settings/auth/AccountQuota";
import { useQuotaDisplay } from "@/components/quota/useQuotaDisplay";

import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { fieldClass } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import {
  CodexTimerBatch,
  type AutomationAccount,
  type BatchScope,
} from "./CodexTimerBatch";
import "./CodexAutomation.css";

interface CodexOauthAccountQuotaProps {
  /** cc-switch 自管的 ChatGPT 账号 ID */
  accountId: string;
  /** 账号名，拼进刷新按钮的无障碍名字 */
  login?: string;
  accounts?: AutomationAccount[];
}

export type CodexAutomationOptions = {
  enabled: boolean;
  prompt: string;
  conversation: string;
  model: string;
  effort: string;
  rotate: boolean;
  restart: boolean;
  resume: string;
  proceed: boolean;
  auto_resume: boolean;
  resume_prompt: string;
};
type Recovery = {
  thread_id: string;
  state: string;
  at: number;
  submitted?: boolean;
  started?: boolean;
};
type Timer = {
  due: number;
  status: string;
  options: CodexAutomationOptions;
  last_event?: string;
  last_at?: number;
  recovery?: Recovery[];
};
const resumePromptLimit = 2000;
// Apply successful batch replies to mounted rows before the next timer poll.
const timerListeners = new Set<(updates: Record<string, Timer>) => void>();

function scopedOptions(o: CodexAutomationOptions, scope: BatchScope) {
  const { enabled, prompt, conversation, model, effort, ...switchSettings } = o;
  if (scope === "switch") return switchSettings;
  if (scope === "send") return { enabled, prompt, conversation, model, effort };
  return o;
}

type Thread = { id: string; name: string; updated: number };
type Model = { id: string; levels: string[] };
const field = cn(
  fieldClass,
  "block h-9 min-w-0 truncate pe-2 dark:[color-scheme:dark]",
);
const fieldLabel = "grid min-w-0 gap-1.5 text-body font-medium text-fg-2";
const names: Record<string, string> = {
  low: "低",
  medium: "中",
  high: "高",
  xhigh: "极高",
  max: "最大",
  ultra: "超高",
  persistent: "持续",
};
const status: Record<string, string> = {
  review: "请复核设置",
  none: "无可用备选",
  standby: "等待直连",
  weekly: "周额度用完",
  exhausted: "五小时已用完",
  switched: "已切换",
  opened: "已请求打开",
  continued: "已继续",
  reopen: "请核对重启",
  sent: "已发送",
  error: "执行失败",
  identity: "等待账号匹配",
  changed: "状态有变化",
  unverified: "请核对登录",
  busy: "会话不可用",
  desktop_busy: "桌面端忙碌",
  reopened_continued: "已续发",
  resume_failed: "续发失败",
  restart_failed: "重启失败",
  open_failed: "请核对窗口",
  restoring: "正在重开",
  completed: "会话已完成",
  recovering: "正在恢复",
  no_match: "无中断会话",
  scan_failed: "识别失败",
  partial: "部分未恢复",
  batch_done: "全部已完成",
  recovery_aborted: "恢复已停止",
};

const eventText: Record<string, string> = {
  switched: "已切换账号",
  unverified: "已切换，未能核实新账号",
  continued: "已切换账号并发送续发指令",
  opened: "已请求打开会话",
  reopened_continued: "桌面端仍在后台，已用新账号续发",
  reopen: "桌面端仍在后台，已请求打开会话",
  changed: "会话或账号已变，未续发",
  resume_failed: "续发失败，请检查会话",
  restart_failed: "重启失败，请检查桌面端",
  open_failed: "未能确认桌面窗口，指令可能已发送，请先核对下方恢复结果",
  restoring: "正在重新打开桌面端",
  busy: "会话忙碌或不可用",
  desktop_busy: "桌面端有任务运行或仍未退出，已跳过续发",
  completed: "上一轮已完成，未续发",
  recovering: "正在按顺序恢复会话",
  no_match: "没有匹配的额度中断会话，未续发",
  scan_failed: "未能完整读取近期会话",
  partial: "部分会话未恢复，请查看下方记录",
  batch_done: "本次恢复的任务已全部完成",
  recovery_aborted: "恢复已停止，请查看下方记录",
};

const recoveryStates: Record<string, [string, string]> = {
  queued: ["等待恢复", "text-fg-2"],
  checking: ["正在核对账号与会话", "text-action-text"],
  submitting: ["正在加入桌面会话队列", "text-action-text"],
  submitted: ["已排队，等待桌面端启动", "text-action-text"],
  running: ["桌面任务已启动", "text-success-text"],
  completed: ["已完成", "text-success-text"],
  changed: ["已有新消息或状态变化，已跳过", "text-fg-2"],
  busy: ["会话正在运行，已跳过", "text-fg-2"],
  writer_busy: ["会话被其他窗口或进程占用，未续发", "text-warning-text"],
  desktop_busy: ["桌面端忙碌或未退出，已跳过", "text-warning-text"],
  queue_failed: ["桌面端不支持排队或拒绝了指令", "text-danger-text"],
  queue_busy: ["已有消息排队，已跳过", "text-fg-2"],
  queue_pending: ["未能确认队列状态，请先核对", "text-warning-text"],
  withdrawn: ["桌面端未接收，已撤回", "text-warning-text"],
  open_failed: ["未能打开桌面会话", "text-danger-text"],
  duplicate: ["此轮已处理，已跳过", "text-fg-2"],
  read_failed: ["无法读取会话", "text-danger-text"],
  resume_failed: ["无法加载会话", "text-danger-text"],
  submit_failed: ["指令提交失败", "text-danger-text"],
  unconfirmed: ["无法确认提交结果，未重试", "text-warning-text"],
  interrupted: ["任务中断", "text-warning-text"],
  turn_failed: ["任务执行失败", "text-danger-text"],
  quota: ["新账号额度不足", "text-danger-text"],
  rate_limited: ["请求频率超限", "text-warning-text"],
  auth_failed: ["登录失效或无权限", "text-danger-text"],
  context_full: ["会话上下文已满", "text-danger-text"],
  network_failed: ["网络连接或响应中断", "text-danger-text"],
  server_busy: ["服务繁忙", "text-warning-text"],
  unverified: ["账号已变更或无法核实", "text-warning-text"],
  account_failed: ["无法核对新账号", "text-danger-text"],
  blocked: ["登录或权限不符，无法恢复", "text-danger-text"],
  restart_failed: ["未能确认桌面端已重启", "text-danger-text"],
  aborted: ["恢复已停止", "text-warning-text"],
  save_failed: ["无法保存恢复记录", "text-danger-text"],
  needs_input: ["等待手动确认或输入", "text-warning-text"],
  timeout: ["读取或等待响应超时", "text-danger-text"],
};

function RecoveryList({
  results,
  threads,
}: {
  results: Recovery[];
  threads: Thread[];
}) {
  return (
    <section aria-label="最近一次恢复" className="pt-1">
      <div className="flex items-center justify-between gap-2 pb-1">
        <h3 className="text-strong">最近一次恢复</h3>
        <span className="text-caption tabular-nums text-fg-3">
          {results.length} 个会话
        </span>
      </div>
      <ol aria-live="polite" className="divide-y divide-border">
        {results.map(({ thread_id, state, at, submitted, started }) => {
          const name = threads.find((t) => t.id === thread_id)?.name;
          const progress = ["submitted", "running", "completed"].includes(state)
            ? ""
            : [submitted && "已提交", started && "已启动"]
                .filter(Boolean)
                .join(" · ");
          const [label, tone] = recoveryStates[state] ?? [
            "状态未知，请检查会话",
            "text-fg-2",
          ];
          return (
            <li
              key={thread_id}
              className="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 py-2 min-[540px]:grid-cols-[minmax(0,1fr)_auto_auto]"
            >
              <span className="truncate text-body">
                {name || "会话 " + thread_id.slice(-6)}
              </span>
              <span
                className={cn(
                  "col-span-2 text-caption min-[540px]:col-span-1",
                  tone,
                )}
              >
                {progress && progress + " · "}
                {state === "unconfirmed" && submitted
                  ? "未能确认最终结果，未重试"
                  : label}
              </span>
              <span className="col-start-2 row-start-1 text-caption tabular-nums text-fg-3 min-[540px]:col-start-3">
                {new Date(at * 1000).toLocaleTimeString("zh-CN", {
                  hour12: false,
                })}
              </span>
            </li>
          );
        })}
      </ol>
    </section>
  );
}

function SettingSwitch({
  title,
  hint,
  checked,
  onChange,
  primary = false,
}: {
  title: string;
  hint?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  primary?: boolean;
}) {
  const id = React.useId();
  return (
    <div>
      <div className="flex min-h-7 items-center justify-between gap-4">
        <label
          htmlFor={id}
          className={cn(
            "flex-1 cursor-pointer",
            primary ? "text-section" : "text-body font-medium",
          )}
        >
          {title}
        </label>
        <Switch
          id={id}
          checked={checked}
          onCheckedChange={onChange}
          aria-describedby={hint ? id + "-hint" : undefined}
        />
      </div>
      {hint && (
        <p
          id={id + "-hint"}
          className="mt-0.5 text-caption leading-relaxed text-fg-2"
        >
          {hint}
        </p>
      )}
    </div>
  );
}

function HiToggle({
  accountId,
  login,
  accounts = [],
}: CodexOauthAccountQuotaProps) {
  const [panel, setPanel] = React.useState<"send" | "switch">("send");
  const [timer, setTimer] = React.useState<Timer>();
  const [draft, setDraft] = React.useState<CodexAutomationOptions>();
  const [batch, setBatch] = React.useState(false);
  const [threads, setThreads] = React.useState<Thread[]>([]);
  const [models, setModels] = React.useState<Model[]>([]);
  const [saving, setSaving] = React.useState(false);
  const [message, setMessage] = React.useState("");
  const [warnings, setWarnings] = React.useState<string[]>([]);
  const [loading, setLoading] = React.useState(false);
  const [readFailed, setReadFailed] = React.useState(false);
  const editing = !!draft;
  const tracking = editing && !batch && panel === "switch";
  const recoveryChoice = React.useId();
  const revision = React.useRef(0);
  const loadId = React.useRef(0);
  React.useEffect(() => {
    const refresh = (updates: Record<string, Timer>) => {
      if (Object.prototype.hasOwnProperty.call(updates, accountId)) {
        revision.current++;
        setReadFailed(false);
        setTimer(updates[accountId]);
      }
    };
    timerListeners.add(refresh);
    return () => {
      timerListeners.delete(refresh);
    };
  }, [accountId]);
  React.useEffect(() => {
    if (editing && !tracking) return;
    const sync = async () => {
      const n = ++revision.current;
      try {
        const v = await invoke<Timer>("codex_hi_timer", {
          accountId,
          options: null,
        });
        if (n === revision.current) {
          setTimer(v);
          setReadFailed(false);
        }
      } catch {
        if (n === revision.current) setReadFailed(true);
      }
    };
    void sync();
    const interval = window.setInterval(sync, tracking ? 3000 : 15000);
    return () => {
      window.clearInterval(interval);
      revision.current++;
    };
  }, [accountId, editing, tracking]);
  const loadChoices = async () => {
    const n = ++loadId.current;
    setMessage("");
    setThreads([]);
    setModels([]);
    setLoading(true);
    setWarnings([]);
    const result = await Promise.allSettled([
      invoke<Model[]>("codex_timer_models", { accountId }),
      invoke<Thread[]>("codex_timer_threads"),
    ]);
    if (loadId.current !== n) return;
    const [m, t] = result;
    setModels(m.status === "fulfilled" ? m.value : []);
    setThreads(t.status === "fulfilled" ? t.value : []);
    setWarnings([
      ...(m.status === "rejected" ? ["模型列表不可用，检查账号登录。"] : []),
      ...(t.status === "rejected" ? ["请检查本机 Codex 桌面端。"] : []),
    ]);
    setLoading(false);
  };
  const close = () => {
    if (saving) return;
    loadId.current++;
    setMessage("");
    setBatch(false);
    setDraft(undefined);
  };
  const levels = models.find((m) => m.id === draft?.model)?.levels ?? [];
  const save = async (scope: BatchScope = "all", targets?: string[]) => {
    if (!draft || saving || (batch && !targets?.length)) return;
    const o = {
      ...draft,
      prompt: draft.prompt.trim() || "hi",
      resume_prompt: draft.resume_prompt.trim(),
      restart: draft.rotate && draft.restart,
      proceed: draft.rotate && draft.restart && draft.proceed,
    };
    const manual = scope !== "send" && o.restart && !o.auto_resume;
    if (manual && !o.resume) {
      setPanel("switch");
      setMessage("请选择切号后恢复的会话。");
      return;
    }
    if (scope !== "send" && o.proceed && !o.resume_prompt) {
      setPanel("switch");
      setMessage("请输入续发指令。");
      return;
    }
    if (
      scope !== "send" &&
      o.proceed &&
      Array.from(o.resume_prompt).length > resumePromptLimit
    ) {
      setPanel("switch");
      setMessage("续发指令最多可写 2000 个字符。");
      return;
    }
    if (Array.from(o.resume_prompt).length > resumePromptLimit) {
      o.resume_prompt = timer?.options.resume_prompt || "继续";
    }
    o.resume_prompt ||= "继续";
    if (
      scope !== "switch" &&
      o.enabled &&
      o.model &&
      (!models.some((m) => m.id === o.model) ||
        (o.effort && !levels.includes(o.effort)))
    ) {
      setPanel("send");
      setMessage("请重新选择可用模型及思考强度。");
      return;
    }
    if (
      (scope !== "switch" &&
        o.enabled &&
        o.conversation &&
        !threads.some((t) => t.id === o.conversation)) ||
      (manual && !threads.some((t) => t.id === o.resume))
    ) {
      setPanel(
        manual && !threads.some((t) => t.id === o.resume) ? "switch" : "send",
      );
      setMessage("请选择可用会话。");
      return;
    }
    setSaving(true);
    try {
      if (targets) {
        const updates = await invoke<Record<string, Timer>>(
          "codex_hi_timer_batch",
          {
            accountIds: targets,
            options: scopedOptions(o, scope),
            scope,
          },
        );
        timerListeners.forEach((notify) => notify(updates));
        toast.success("已更新 " + targets.length + " 个账号的自动化设置");
      } else {
        const next = await invoke<Timer>("codex_hi_timer", {
          accountId,
          options: o,
        });
        setTimer(next);
      }
      setBatch(false);
      setDraft(undefined);
      setMessage("");
    } catch (e) {
      setMessage(String(e));
    } finally {
      setSaving(false);
    }
  };
  const change = (v: Partial<CodexAutomationOptions>) => {
    setMessage("");
    setDraft((prev) => prev && { ...prev, ...v });
  };
  const pickThread = (title: string, key: "resume" | "conversation") => (
    <label className={fieldLabel}>
      {title}
      <select
        className={field}
        disabled={loading}
        value={draft?.[key]}
        onChange={(e) => change({ [key]: e.target.value })}
      >
        <option value="">
          {loading
            ? "正在读取会话…"
            : key === "resume"
              ? threads.length
                ? "请选择会话"
                : "没有可恢复的本机会话"
              : "临时消息 · 不写入桌面会话"}
        </option>
        {draft?.[key] && !threads.some((t) => t.id === draft[key]) && (
          <option value={draft[key]}>原会话未找到</option>
        )}
        {threads.map((t) => (
          <option key={t.id} value={t.id}>
            {t.name || "未命名会话"} ·{" "}
            {new Date(t.updated * 1000).toLocaleDateString()} · {t.id.slice(-6)}
          </option>
        ))}
      </select>
    </label>
  );
  const label = timer?.options.enabled
    ? timer.options.rotate
      ? "发送 + 切号"
      : "自动发送"
    : timer?.options.rotate
      ? "自动切号"
      : "自动化";
  const when =
    timer?.due && timer.options.enabled && timer.due * 1000 > Date.now()
      ? new Date(timer.due * 1000).toLocaleTimeString([], {
          hour: "2-digit",
          minute: "2-digit",
        })
      : "";
  const last = timer?.last_event && eventText[timer.last_event];
  const lastTime = timer?.last_at
    ? new Date(timer.last_at * 1000).toLocaleString("zh-CN", {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      })
    : "";
  const summary = readFailed ? "读取失败" : status[timer?.status ?? ""] || when;
  const charCount = Array.from(draft?.resume_prompt ?? "").length;
  return (
    <div
      className="codex-automation flex shrink-0 flex-col items-center gap-0.5"
      onClick={(e) => e.stopPropagation()}
    >
      <Button
        type="button"
        size="compact"
        variant="neutral"
        className="min-w-[74px] px-2"
        disabled={!timer}
        aria-haspopup="dialog"
        aria-label={"自动化设置 " + login}
        title={
          last ? [lastTime, last].filter(Boolean).join(" · ") : "自动化设置"
        }
        onClick={() => {
          if (timer) {
            setPanel(
              timer.options.rotate && (!timer.options.enabled || !!last)
                ? "switch"
                : "send",
            );
            setDraft({
              ...timer.options,
              auto_resume: timer.options.auto_resume ?? false,
              resume_prompt: timer.options.resume_prompt || "继续",
            });
            void loadChoices();
          }
        }}
      >
        {(timer?.options.enabled || timer?.options.rotate) && (
          <span
            className="size-1.5 rounded-full bg-action"
            aria-hidden="true"
          />
        )}
        {label}
      </Button>
      {summary && (
        <span className="text-caption tabular-nums text-fg-3">{summary}</span>
      )}
      <Dialog
        open={!!draft}
        onOpenChange={(v) => {
          if (!v) close();
        }}
      >
        <DialogContent
          zIndex="nested"
          className="max-h-[calc(100dvh-32px)] w-[calc(100vw-32px)] max-w-[592px] overflow-hidden text-body"
        >
          <DialogHeader
            className={cn(
              "border-b border-border px-4 pt-4 min-[480px]:px-6",
              !batch && "pb-0",
            )}
          >
            <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
              <DialogTitle className="text-[17px] leading-6">
                {batch ? "批量应用自动化设置" : "Codex 自动化"}
              </DialogTitle>
              <DialogDescription
                title={login}
                className="min-w-0 truncate text-body"
              >
                {batch && "来源 · "}
                {login || "当前账号"}
              </DialogDescription>
            </div>
            {!batch && last && (
              <div className="mt-1 flex flex-wrap items-baseline gap-x-2 text-caption text-fg-2">
                <span className="text-fg-3">上次切号</span>
                <span className="tabular-nums">{lastTime}</span>
                <span
                  className={cn(
                    timer?.last_event?.endsWith("failed") && "text-danger-text",
                  )}
                >
                  {last}
                </span>
              </div>
            )}
            {!batch && draft && (
              <div
                role="group"
                aria-label="自动化选项"
                className="mt-1 flex gap-6"
              >
                {(["send", "switch"] as const).map((key) => (
                  <button
                    type="button"
                    key={key}
                    aria-pressed={panel === key}
                    onClick={() => setPanel(key)}
                    className={cn(
                      "flex min-h-10 items-center gap-2 border-b-2 text-strong transition-colors focus-visible:outline-ring",
                      panel === key
                        ? "border-action text-fg-1"
                        : "border-transparent text-fg-2 hover:text-fg-1",
                    )}
                  >
                    {key === "send" ? "定时发送" : "切号与恢复"}
                    {(key === "send" ? draft.enabled : draft.rotate) && (
                      <span
                        className="size-1.5 rounded-full bg-action"
                        aria-hidden="true"
                      />
                    )}
                  </button>
                ))}
              </div>
            )}
          </DialogHeader>
          {draft && batch && (
            <CodexTimerBatch
              accounts={accounts}
              accountId={accountId}
              initialScope={panel}
              options={draft}
              threads={threads}
              effort={names[draft.effort] || draft.effort}
              saving={saving}
              message={message}
              clearMessage={() => setMessage("")}
              onBack={() => {
                setMessage("");
                setBatch(false);
              }}
              onConfirm={(scope, ids) => void save(scope, ids)}
            />
          )}
          {draft && !batch && (
            <>
              <div
                key={panel}
                className="min-h-0 flex-auto overflow-y-auto overscroll-contain px-4 min-[480px]:px-6"
              >
                {warnings.length > 0 && (
                  <div
                    role="status"
                    className="mt-4 flex items-center justify-between gap-3 rounded-control bg-warning-soft px-3 py-2 text-caption text-warning-text"
                  >
                    <div>
                      {warnings.map((w) => (
                        <p key={w}>{w}</p>
                      ))}
                    </div>
                    <Button
                      variant="neutral"
                      size="compact"
                      onClick={() => void loadChoices()}
                    >
                      重试
                    </Button>
                  </div>
                )}
                {panel === "send" ? (
                  <section className="space-y-3 py-4">
                    <SettingSwitch
                      title="额度刷新后发送消息"
                      primary
                      checked={draft.enabled}
                      onChange={(enabled) => change({ enabled })}
                      hint="每轮发送一次，消耗此账号额度。首次开启时若用量为零，约 10 秒后发送。"
                    />
                    <div className="grid min-w-0 gap-3">
                      {pickThread("发送到", "conversation")}
                      {draft.conversation && (
                        <p className="-mt-1.5 text-caption text-fg-3">
                          仅当本机 Codex 登录此账号时，才会发送到所选会话。
                        </p>
                      )}
                      <div className="grid min-w-0 gap-3 min-[480px]:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                        <label className={fieldLabel}>
                          模型
                          <select
                            className={field}
                            disabled={loading}
                            value={draft.model}
                            onChange={(e) =>
                              change({ model: e.target.value, effort: "" })
                            }
                          >
                            <option value="">
                              {loading ? "正在读取模型…" : "自动选择"}
                            </option>
                            {draft.model &&
                              !models.some((m) => m.id === draft.model) && (
                                <option value={draft.model}>
                                  原模型不可用
                                </option>
                              )}
                            {models.map((m) => (
                              <option key={m.id} value={m.id}>
                                {m.id}
                              </option>
                            ))}
                          </select>
                        </label>
                        <label className={fieldLabel}>
                          思考强度
                          <select
                            className={field}
                            disabled={!levels.length}
                            value={draft.effort}
                            onChange={(e) => change({ effort: e.target.value })}
                          >
                            <option value="">沿用默认强度</option>
                            {levels.map((l) => (
                              <option key={l} value={l}>
                                {names[l] || l} · {l}
                              </option>
                            ))}
                          </select>
                        </label>
                      </div>
                      <label className={fieldLabel}>
                        发送内容
                        <Textarea
                          className="min-h-[60px] resize-y font-normal"
                          rows={2}
                          placeholder="hi"
                          value={draft.prompt}
                          onChange={(e) => change({ prompt: e.target.value })}
                        />
                      </label>
                    </div>
                  </section>
                ) : (
                  <section className="space-y-3 py-4">
                    <SettingSwitch
                      title="参与额度耗尽自动切号"
                      primary
                      hint="至少为两个直连官方账号开启。五小时或周额度用完时，自动切换到下一个有余量的账号。"
                      checked={draft.rotate}
                      onChange={(rotate) => change({ rotate })}
                    />
                    {draft.rotate && (
                      <div className="space-y-3 rounded-panel bg-sidebar px-4 py-3">
                        <SettingSwitch
                          title="切出此账号后重启 Codex"
                          hint={
                            draft.restart
                              ? "尝试正常退出并重开桌面端。有其他任务运行时不会强制退出。"
                              : undefined
                          }
                          checked={draft.restart}
                          onChange={(restart) => change({ restart })}
                        />
                        {draft.restart && (
                          <>
                            <fieldset className="min-w-0">
                              <legend className="mb-1.5 text-body font-medium text-fg-2">
                                恢复目标
                              </legend>
                              <div className="grid grid-cols-2 gap-1 rounded-control border border-border p-0.5">
                                {[false, true].map((auto) => (
                                  <label
                                    key={String(auto)}
                                    className="min-w-0 cursor-pointer"
                                  >
                                    <input
                                      type="radio"
                                      className="peer sr-only"
                                      name={recoveryChoice}
                                      checked={draft.auto_resume === auto}
                                      onChange={() =>
                                        change({ auto_resume: auto })
                                      }
                                    />
                                    <span className="flex min-h-8 items-center justify-center rounded-control px-1 text-body text-fg-2 peer-checked:bg-surface peer-checked:font-medium peer-checked:text-fg-1 peer-checked:shadow-sm peer-focus-visible:ring-2 peer-focus-visible:ring-ring">
                                      {auto ? "自动识别" : "指定会话"}
                                    </span>
                                  </label>
                                ))}
                              </div>
                            </fieldset>
                            {draft.auto_resume ? (
                              <p className="-mt-1 text-caption leading-relaxed text-fg-2">
                                检查本机所有账号最近 10
                                分钟的桌面会话，只匹配明确报额度耗尽的会话。
                                {draft.proceed
                                  ? "按中断先后依次排队，已有新消息的会话会跳过。"
                                  : "只打开最早中断的会话，不发送消息。"}
                              </p>
                            ) : (
                              pickThread("切号后恢复", "resume")
                            )}
                            <SettingSwitch
                              title={
                                draft.auto_resume
                                  ? "自动续发指令"
                                  : "上一轮失败或中断时自动续发"
                              }
                              checked={draft.proceed}
                              hint={
                                draft.proceed
                                  ? "核对账号和会话后，将指令加入原会话队列，打开 Codex 桌面端执行。失败时不会在后台补发。"
                                  : undefined
                              }
                              onChange={(proceed) => change({ proceed })}
                            />
                            {draft.proceed && (
                              <>
                                <label className={fieldLabel}>
                                  <span className="flex items-center justify-between gap-2">
                                    续发指令
                                    <span
                                      aria-hidden="true"
                                      className={cn(
                                        "text-caption font-normal tabular-nums",
                                        charCount > resumePromptLimit
                                          ? "text-danger-text"
                                          : "text-fg-3",
                                      )}
                                    >
                                      {charCount} / {resumePromptLimit}
                                    </span>
                                  </span>
                                  <Textarea
                                    className="min-h-[60px] resize-y font-normal"
                                    rows={2}
                                    placeholder="继续"
                                    value={draft.resume_prompt}
                                    aria-invalid={charCount > resumePromptLimit}
                                    onChange={(e) =>
                                      change({ resume_prompt: e.target.value })
                                    }
                                  />
                                </label>
                                <p className="text-caption leading-relaxed text-warning-text">
                                  续发沿用桌面会话的模型、权限和工具，可能修改文件。
                                  {draft.auto_resume
                                    ? "所有匹配会话"
                                    : "所选会话"}
                                  的上下文将发送给新账号并消耗其额度。
                                </p>
                              </>
                            )}
                          </>
                        )}
                      </div>
                    )}
                    {readFailed && (
                      <p
                        role="status"
                        className="text-caption text-warning-text"
                      >
                        暂时无法更新恢复进度，正在重试。
                      </p>
                    )}
                    {!!timer?.recovery?.length && (
                      <RecoveryList
                        results={timer.recovery}
                        threads={threads}
                      />
                    )}
                  </section>
                )}
              </div>
              <DialogFooter className="flex-wrap border-t border-border px-4 py-3 min-[480px]:px-6">
                {message ? (
                  <p
                    role="alert"
                    className="w-full min-w-0 break-words text-caption text-danger-text"
                  >
                    {message}
                  </p>
                ) : loading ? (
                  <span
                    role="status"
                    className="me-auto h-3 w-20 rounded bg-subtle motion-safe:animate-pulse"
                  >
                    <span className="sr-only">正在读取选项</span>
                  </span>
                ) : null}
                {accounts.length > 1 && !loading && (
                  <Button
                    variant="link"
                    className="me-auto px-0"
                    disabled={saving}
                    onClick={() => {
                      setMessage("");
                      setBatch(true);
                    }}
                  >
                    批量应用
                  </Button>
                )}
                <Button variant="neutral" disabled={saving} onClick={close}>
                  取消
                </Button>
                <Button
                  disabled={saving || loading}
                  onClick={() => void save()}
                >
                  {saving ? "正在保存…" : "保存设置"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
/**
 * 授权中心里单个 ChatGPT (Codex OAuth) 账号的额度：账号行右侧的额度条 + 「x 分钟前 ↻」。
 *
 * 按 accountId 查 cc-switch 自管 OAuth token 的订阅额度（和绑定同一账号的供应商卡片共用缓存），
 * 打开页面时查一次，不轮询；点 ↻ 手动重查。
 */
const CodexOauthAccountQuota: React.FC<CodexOauthAccountQuotaProps> = ({
  accountId,
  login = "",
  accounts,
}) => {
  const { t, i18n } = useTranslation();
  const display = useQuotaDisplay();
  const {
    data: quota,
    isFetching: loading,
    refetch,
    manualIdle,
  } = useCodexOauthQuotaByAccountId(accountId, {
    enabled: true,
    autoQuery: false,
  });

  return (
    <>
      <HiToggle
        key={accountId}
        accountId={accountId}
        login={login}
        accounts={accounts}
      />
      <AccountQuotaColumn
        login={login}
        state={subscriptionQuotaState(
          t,
          quota,
          loading,
          i18n.language,
          display,
        )}
        queriedAt={quota?.queriedAt ?? null}
        loading={loading}
        onRefresh={() => void refetch()}
        idle={manualIdle}
      />
    </>
  );
};

export default CodexOauthAccountQuota;
