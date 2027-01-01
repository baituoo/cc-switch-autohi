import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

export type Recovery = {
  thread_id: string;
  state: string;
  at: number;
  submitted?: boolean;
  started?: boolean;
};

const recoveryTones: Record<string, string> = {
  waiting_quota: "text-warning-text",
  waiting_verify: "text-fg-2",
  monitor_unknown: "text-warning-text",
  queued: "text-fg-2",
  checking: "text-action-text",
  waiting_idle: "text-fg-2",
  switch_waiting: "text-fg-2",
  idle_unknown: "text-warning-text",
  timed_switching: "text-action-text",
  switch_blocked: "text-warning-text",
  switch_failed: "text-danger-text",
  default_failed: "text-danger-text",
  quota_changed: "text-warning-text",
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
  quota: "text-warning-text",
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

export function RecoveryList({
  results,
  threads,
  heading,
}: {
  results: Recovery[];
  threads: { id: string; name: string }[];
  heading?: string;
}) {
  const { t, i18n } = useTranslation();
  return (
    <section
      aria-label={heading ?? t("codexAutomation.latestRecovery")}
      className="pt-1 [container-type:inline-size]"
    >
      <div className="flex items-center justify-between gap-2 pb-1">
        <h3 className="text-strong">
          {heading ?? t("codexAutomation.latestRecovery")}
        </h3>
        <span className="text-caption tabular-nums text-fg-3">
          {t("codexAutomation.threadCount", { count: results.length })}
        </span>
      </div>
      <ol
        aria-live="polite"
        className="codex-recovery-list divide-y divide-border"
      >
        {results.map(({ thread_id, state, at, submitted, started }) => {
          const name = threads.find((t) => t.id === thread_id)?.name;
          const progress = [
            "submitted",
            "running",
            "completed",
            "quota",
          ].includes(state)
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
              className="codex-recovery-row grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 py-2"
            >
              <span className="truncate text-body" title={name}>
                {name ||
                  t("codexAutomation.thread", { id: thread_id.slice(-6) })}
              </span>
              <span
                className={cn(
                  "codex-recovery-result col-span-2 text-caption [overflow-wrap:anywhere]",
                  tone,
                )}
              >
                {progress && progress + " · "}
                {state === "unconfirmed" && submitted
                  ? t("codexAutomation.recovery.unconfirmedResult")
                  : label}
              </span>
              <span className="codex-recovery-time col-start-2 row-start-1 text-caption tabular-nums text-fg-3">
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
