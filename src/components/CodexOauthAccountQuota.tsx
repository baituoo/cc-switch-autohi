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
  wait_wake_at?: number;
  sessions_enabled?: boolean;
  recovery?: Recovery[];
};
const resumePromptLimit = 2000;
// This is message content shared with the Rust scheduler, independent of UI language.
const defaultResumePrompt = "继续";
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
const recoveryTones: Record<string, string> = {
  queued: "text-fg-2",
  checking: "text-action-text",
  submitting: "text-action-text",
  submitted: "text-action-text",
  running: "text-success-text",
  completed: "text-success-text",
  changed: "text-fg-2",
  busy: "text-fg-2",
  writer_busy: "text-warning-text",
  desktop_busy: "text-warning-text",
  queue_failed: "text-danger-text",
  queue_busy: "text-fg-2",
  queue_pending: "text-warning-text",
  withdrawn: "text-warning-text",
  open_failed: "text-danger-text",
  duplicate: "text-fg-2",
  read_failed: "text-danger-text",
  resume_failed: "text-danger-text",
  submit_failed: "text-danger-text",
  unconfirmed: "text-warning-text",
  interrupted: "text-warning-text",
  turn_failed: "text-danger-text",
  quota: "text-danger-text",
  rate_limited: "text-warning-text",
  auth_failed: "text-danger-text",
  context_full: "text-danger-text",
  network_failed: "text-danger-text",
  server_busy: "text-warning-text",
  unverified: "text-warning-text",
  account_failed: "text-danger-text",
  blocked: "text-danger-text",
  restart_failed: "text-danger-text",
  aborted: "text-warning-text",
  save_failed: "text-danger-text",
  needs_input: "text-warning-text",
  timeout: "text-danger-text",
};

function RecoveryList({
  results,
  threads,
}: {
  results: Recovery[];
  threads: Thread[];
}) {
  const { t, i18n } = useTranslation();
  return (
    <section aria-label={t("codexAutomation.latestRecovery")} className="pt-1">
      <div className="flex items-center justify-between gap-2 pb-1">
        <h3 className="text-strong">{t("codexAutomation.latestRecovery")}</h3>
        <span className="text-caption tabular-nums text-fg-3">
          {t("codexAutomation.threadCount", { count: results.length })}
        </span>
      </div>
      <ol aria-live="polite" className="divide-y divide-border">
        {results.map(({ thread_id, state, at, submitted, started }) => {
          const name = threads.find((t) => t.id === thread_id)?.name;
          const progress = ["submitted", "running", "completed"].includes(state)
            ? ""
            : [
                submitted && t("codexAutomation.submitted"),
                started && t("codexAutomation.started"),
              ]
                .filter(Boolean)
                .join(" · ");
          const tone = recoveryTones[state] ?? "text-fg-2";
          const label = t(`codexAutomation.recovery.${state}`, {
            defaultValue: t("codexAutomation.recovery.unknown"),
          });
          return (
            <li
              key={thread_id}
              className="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 py-2 min-[540px]:grid-cols-[minmax(0,1fr)_auto_auto]"
            >
              <span className="truncate text-body">
                {name ||
                  t("codexAutomation.thread", { id: thread_id.slice(-6) })}
              </span>
              <span
                className={cn(
                  "col-span-2 text-caption min-[540px]:col-span-1",
                  tone,
                )}
              >
                {progress && progress + " · "}
                {state === "unconfirmed" && submitted
                  ? t("codexAutomation.recovery.unconfirmedResult")
                  : label}
              </span>
              <span className="col-start-2 row-start-1 text-caption tabular-nums text-fg-3 min-[540px]:col-start-3">
                {new Date(at * 1000).toLocaleTimeString(i18n.language, {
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
  disabled = false,
}: {
  title: string;
  hint?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  primary?: boolean;
  disabled?: boolean;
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
          disabled={disabled}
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
  const { t, i18n } = useTranslation();
  const effortName = (value: string) =>
    value ? t(`codexAutomation.effort.${value}`, { defaultValue: value }) : "";
  const [panel, setPanel] = React.useState<"send" | "switch">("send");
  const [timer, setTimer] = React.useState<Timer>();
  const sessionsEnabled = timer?.sessions_enabled !== false;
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
    // Schedule the next read only after this one settles. A slow IPC call must
    // not compete with a newer poll or restart polling after a panel change.
    let stopped = false;
    let nextRead: number | undefined;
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
      } finally {
        if (!stopped) {
          nextRead = window.setTimeout(sync, tracking ? 3000 : 15000);
        }
      }
    };
    void sync();
    return () => {
      stopped = true;
      window.clearTimeout(nextRead);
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
      sessionsEnabled
        ? invoke<Thread[]>("codex_timer_threads")
        : Promise.resolve<Thread[]>([]),
    ]);
    if (loadId.current !== n) return;
    const [modelResult, threadResult] = result;
    setModels(modelResult.status === "fulfilled" ? modelResult.value : []);
    setThreads(threadResult.status === "fulfilled" ? threadResult.value : []);
    setWarnings([
      ...(modelResult.status === "rejected"
        ? ["codexAutomation.modelsFailed"]
        : []),
      ...(threadResult.status === "rejected"
        ? ["codexAutomation.threadsFailed"]
        : []),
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
      setMessage(t("codexAutomation.chooseRecovery"));
      return;
    }
    if (scope !== "send" && o.proceed && !o.resume_prompt) {
      setPanel("switch");
      setMessage(t("codexAutomation.enterPrompt"));
      return;
    }
    if (
      scope !== "send" &&
      o.proceed &&
      Array.from(o.resume_prompt).length > resumePromptLimit
    ) {
      setPanel("switch");
      setMessage(
        t("codexAutomation.promptLimit", { limit: resumePromptLimit }),
      );
      return;
    }
    if (Array.from(o.resume_prompt).length > resumePromptLimit) {
      o.resume_prompt = timer?.options.resume_prompt || defaultResumePrompt;
    }
    o.resume_prompt ||= defaultResumePrompt;
    if (
      scope !== "switch" &&
      o.enabled &&
      o.model &&
      (!models.some((m) => m.id === o.model) ||
        (o.effort && !levels.includes(o.effort)))
    ) {
      setPanel("send");
      setMessage(t("codexAutomation.chooseModel"));
      return;
    }
    if (
      sessionsEnabled &&
      ((scope !== "switch" &&
        o.enabled &&
        o.conversation &&
        !threads.some((t) => t.id === o.conversation)) ||
        (manual && !threads.some((t) => t.id === o.resume)))
    ) {
      setPanel(
        manual && !threads.some((t) => t.id === o.resume) ? "switch" : "send",
      );
      setMessage(t("codexAutomation.chooseThread"));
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
        toast.success(t("codexAutomation.updated", { count: targets.length }));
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
        disabled={loading || (!sessionsEnabled && !draft?.[key])}
        value={draft?.[key]}
        onChange={(e) => change({ [key]: e.target.value })}
      >
        <option value="">
          {loading
            ? t("codexAutomation.loadingThreads")
            : key === "resume"
              ? threads.length
                ? t("codexAutomation.selectThread")
                : t("codexAutomation.noThreads")
              : t("codexAutomation.temporaryHint")}
        </option>
        {draft?.[key] && !threads.some((t) => t.id === draft[key]) && (
          <option value={draft[key]}>
            {sessionsEnabled
              ? t("codexAutomation.missingThread")
              : t("codexAutomation.pausedThread")}
          </option>
        )}
        {threads.map((thread) => (
          <option key={thread.id} value={thread.id}>
            {thread.name || t("codexAutomation.untitled")} ·{" "}
            {new Date(thread.updated * 1000).toLocaleDateString(i18n.language)}{" "}
            · {thread.id.slice(-6)}
          </option>
        ))}
      </select>
    </label>
  );
  const label = timer?.options.enabled
    ? timer.options.rotate
      ? t("codexAutomation.sendAndSwitch")
      : t("codexAutomation.autoSend")
    : timer?.options.rotate
      ? t("codexAutomation.autoSwitch")
      : t("codexAutomation.automation");
  const when =
    timer?.due && timer.options.enabled && timer.due * 1000 > Date.now()
      ? new Date(timer.due * 1000).toLocaleTimeString(i18n.language, {
          hour: "2-digit",
          minute: "2-digit",
        })
      : "";
  const wakeAt =
    timer?.status === "recovering" ? timer.wait_wake_at : undefined;
  const last =
    wakeAt !== undefined
      ? wakeAt > Date.now()
        ? t("codexAutomation.expectedWake", {
            time: new Date(wakeAt).toLocaleTimeString(i18n.language, {
              hour12: false,
            }),
          })
        : t("codexAutomation.waitingForIdle")
      : timer?.last_event &&
        t(`codexAutomation.event.${timer.last_event}`, { defaultValue: "" });
  const lastTime = timer?.last_at
    ? new Date(timer.last_at * 1000).toLocaleString(i18n.language, {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      })
    : "";
  const summary = readFailed
    ? t("codexAutomation.readFailed")
    : wakeAt !== undefined
      ? t("codexAutomation.waiting")
      : timer?.status
        ? t(`codexAutomation.status.${timer.status}`, { defaultValue: when })
        : when;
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
        aria-label={
          login
            ? t("codexAutomation.accountSettings", { login })
            : t("codexAutomation.settings")
        }
        title={
          last
            ? [lastTime, last].filter(Boolean).join(" · ")
            : t("codexAutomation.settings")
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
              resume_prompt: timer.options.resume_prompt || defaultResumePrompt,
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
                {batch
                  ? t("codexAutomation.batch.title")
                  : t("codexAutomation.title")}
              </DialogTitle>
              <DialogDescription
                title={login}
                className="min-w-0 truncate text-body"
              >
                {batch
                  ? t("codexAutomation.batch.source", {
                      login: login || t("codexAutomation.currentAccount"),
                    })
                  : login || t("codexAutomation.currentAccount")}
              </DialogDescription>
            </div>
            {!batch && last && (
              <div className="mt-1 flex flex-wrap items-baseline gap-x-2 text-caption text-fg-2">
                <span className="text-fg-3">
                  {t("codexAutomation.lastSwitch")}
                </span>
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
                aria-label={t("codexAutomation.options")}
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
                    {key === "send"
                      ? t("codexAutomation.schedule")
                      : t("codexAutomation.switchAndResume")}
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
              effort={effortName(draft.effort)}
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
                {!sessionsEnabled && (
                  <p
                    role="status"
                    className="mt-4 rounded-control bg-warning-soft px-3 py-2 text-caption text-warning-text"
                  >
                    {t("codexAutomation.sessionsDisabled")}
                  </p>
                )}
                {warnings.length > 0 && (
                  <div
                    role="status"
                    className="mt-4 flex items-center justify-between gap-3 rounded-control bg-warning-soft px-3 py-2 text-caption text-warning-text"
                  >
                    <div>
                      {warnings.map((w) => (
                        <p key={w}>{t(w)}</p>
                      ))}
                    </div>
                    <Button
                      variant="neutral"
                      size="compact"
                      onClick={() => void loadChoices()}
                    >
                      {t("common.retry")}
                    </Button>
                  </div>
                )}
                {panel === "send" ? (
                  <section className="space-y-3 py-4">
                    <SettingSwitch
                      title={t("codexAutomation.sendOnReset")}
                      primary
                      checked={draft.enabled}
                      onChange={(enabled) => change({ enabled })}
                      hint={t("codexAutomation.sendHint")}
                    />
                    <div className="grid min-w-0 gap-3">
                      {pickThread(t("codexAutomation.sendTo"), "conversation")}
                      {draft.conversation && (
                        <p className="-mt-1.5 text-caption text-fg-3">
                          {t("codexAutomation.threadHint")}
                        </p>
                      )}
                      <div className="grid min-w-0 gap-3 min-[480px]:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                        <label className={fieldLabel}>
                          {t("codexAutomation.model")}
                          <select
                            className={field}
                            disabled={loading}
                            value={draft.model}
                            onChange={(e) =>
                              change({ model: e.target.value, effort: "" })
                            }
                          >
                            <option value="">
                              {loading
                                ? t("codexAutomation.loadingModels")
                                : t("codexAutomation.autoModel")}
                            </option>
                            {draft.model &&
                              !models.some((m) => m.id === draft.model) && (
                                <option value={draft.model}>
                                  {t("codexAutomation.missingModel")}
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
                          {t("codexAutomation.reasoning")}
                          <select
                            className={field}
                            disabled={!levels.length}
                            value={draft.effort}
                            onChange={(e) => change({ effort: e.target.value })}
                          >
                            <option value="">
                              {t("codexAutomation.useDefaultEffort")}
                            </option>
                            {levels.map((level) => {
                              const name = effortName(level);
                              return (
                                <option key={level} value={level}>
                                  {name.toLowerCase() === level.toLowerCase()
                                    ? name
                                    : `${name} · ${level}`}
                                </option>
                              );
                            })}
                          </select>
                        </label>
                      </div>
                      <label className={fieldLabel}>
                        {t("codexAutomation.message")}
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
                      title={t("codexAutomation.rotate")}
                      primary
                      hint={t("codexAutomation.rotateHint")}
                      checked={draft.rotate}
                      onChange={(rotate) => change({ rotate })}
                    />
                    {draft.rotate && (
                      <div className="space-y-3 rounded-panel bg-sidebar px-4 py-3">
                        <SettingSwitch
                          title={t("codexAutomation.restart")}
                          hint={
                            draft.restart
                              ? t("codexAutomation.restartHint")
                              : undefined
                          }
                          checked={draft.restart}
                          disabled={!sessionsEnabled && !draft.restart}
                          onChange={(restart) => change({ restart })}
                        />
                        {draft.restart && sessionsEnabled && (
                          <>
                            <fieldset className="min-w-0">
                              <legend className="mb-1.5 text-body font-medium text-fg-2">
                                {t("codexAutomation.target")}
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
                                      {auto
                                        ? t("codexAutomation.detect")
                                        : t("codexAutomation.manual")}
                                    </span>
                                  </label>
                                ))}
                              </div>
                            </fieldset>
                            {draft.auto_resume ? (
                              <p className="-mt-1 text-caption leading-relaxed text-fg-2">
                                {t("codexAutomation.scan")}{" "}
                                {draft.proceed
                                  ? t("codexAutomation.queueInOrder")
                                  : t("codexAutomation.openFirst")}
                              </p>
                            ) : (
                              pickThread(
                                t("codexAutomation.resumeAfterSwitch"),
                                "resume",
                              )
                            )}
                            <SettingSwitch
                              title={
                                draft.auto_resume
                                  ? t("codexAutomation.followUp")
                                  : t("codexAutomation.followUpOnFailure")
                              }
                              checked={draft.proceed}
                              hint={
                                draft.proceed
                                  ? t("codexAutomation.followUpHint")
                                  : undefined
                              }
                              onChange={(proceed) => change({ proceed })}
                            />
                            {draft.proceed && (
                              <>
                                <label className={fieldLabel}>
                                  <span className="flex items-center justify-between gap-2">
                                    {t("codexAutomation.prompt")}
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
                                    placeholder={defaultResumePrompt}
                                    value={draft.resume_prompt}
                                    aria-invalid={charCount > resumePromptLimit}
                                    onChange={(e) =>
                                      change({ resume_prompt: e.target.value })
                                    }
                                  />
                                </label>
                                <p className="text-caption leading-relaxed text-warning-text">
                                  {t("codexAutomation.permissions")}{" "}
                                  {draft.auto_resume
                                    ? t("codexAutomation.allContext")
                                    : t("codexAutomation.oneContext")}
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
                        {t("codexAutomation.retrying")}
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
                    <span className="sr-only">
                      {t("codexAutomation.loadingOptions")}
                    </span>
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
                    {t("codexAutomation.openBatch")}
                  </Button>
                )}
                <Button variant="neutral" disabled={saving} onClick={close}>
                  {t("common.cancel")}
                </Button>
                <Button
                  disabled={saving || loading}
                  onClick={() => void save()}
                >
                  {saving
                    ? t("codexAutomation.saving")
                    : t("codexAutomation.save")}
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
