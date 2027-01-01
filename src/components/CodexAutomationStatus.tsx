import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { cn } from "@/lib/utils";
import { durationStr } from "@/components/quota/quotaRules";
import type { AutomationAccount } from "./CodexTimerBatch";
import { RecoveryList, type Recovery } from "./CodexRecoveryList";
import "./CodexAutomation.css";

type Batch = {
  source: string;
  target: string | null;
  event: string;
  at: number;
  live: boolean;
  wait_wake_at: number | null;
  recovery: Recovery[];
  titles: Record<string, string>;
};

type Quota = { five_used: number; week_used: number; resets_at: number | null };

type Status = {
  current: string | null;
  current_quota: Quota | null;
  mode:
    | "preview"
    | "selected"
    | "checking"
    | "off"
    | "reauth"
    | "unmanaged"
    | "noCandidates"
    | "unknown"
    | "exhausted";
  target: {
    account: string;
    quota: Quota;
  } | null;
  issue: "identity" | "error" | "quota_unavailable" | "quota_failed" | null;
  recovery_paused: boolean;
  batches: Batch[];
};

function useAutomationStatus(accounts: AutomationAccount[]) {
  const result = useQuery({
    queryKey: ["codex-automation-status", accounts.map(({ id }) => id)],
    queryFn: () => invoke<Status | null>("codex_automation_status"),
    networkMode: "always",
    retry: false,
    gcTime: 0,
    refetchInterval: ({ state: { data } }) =>
      data &&
      (["checking", "selected", "unknown"].includes(data.mode) ||
        data.batches.some((b) => b.live))
        ? 3000
        : 10000,
  });
  const { refetch } = result;
  useEffect(() => {
    const refresh = () => void refetch();
    window.addEventListener("codex-automation-updated", refresh);
    return () =>
      window.removeEventListener("codex-automation-updated", refresh);
  }, [refetch]);
  return result;
}

function progressLabel(event: string) {
  switch (event) {
    case "waiting_quota":
    case "waiting_verify":
    case "monitoring":
      return "codexAutomation.status." + event;
    default:
      return "codexAutomation.overview.active";
  }
}

function BatchResult({
  batch,
  name,
}: {
  batch: Batch;
  name: (id: string) => string;
}) {
  const { t, i18n } = useTranslation();
  const {
    source,
    target,
    at,
    event,
    live,
    wait_wake_at: wake,
    recovery,
    titles,
  } = batch;
  const time = new Date(at * 1000).toLocaleString(i18n.language, {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  const description =
    live && wake != null
      ? wake > Date.now()
        ? t("codexAutomation.expectedWake", {
            time: new Date(wake).toLocaleTimeString(i18n.language, {
              hour12: false,
            }),
          })
        : t("codexAutomation.waitingForIdle")
      : t(`codexAutomation.event.${event}`, {
          defaultValue: t("codexAutomation.recovery.unknown"),
        });
  const failed =
    event.endsWith("_failed") ||
    [
      "partial",
      "delivery_failed",
      "task_failed",
      "recovery_aborted",
      "unverified",
      "desktop_busy",
      "busy",
    ].includes(event);
  return (
    <div className="min-w-0 border-t border-border pt-2.5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 text-caption text-fg-2">
        <div className="min-w-0 [overflow-wrap:anywhere]">
          <span className="me-2 font-medium text-fg-1">
            {t(live ? progressLabel(event) : "codexAutomation.overview.latest")}
          </span>
          <bdi>{name(source)}</bdi>
          {target && (
            <>
              {" "}
              → <bdi>{name(target)}</bdi>
            </>
          )}
        </div>
        <time
          className="tabular-nums text-fg-3"
          dateTime={new Date(at * 1000).toISOString()}
        >
          {time}
        </time>
      </div>
      <p
        className={cn(
          "mt-1 text-caption",
          ["waiting_quota", "quota_again"].includes(event)
            ? "text-warning-text"
            : live
              ? "text-action-text"
              : failed
                ? "text-danger-text"
                : "text-fg-2",
        )}
      >
        {description}
      </p>
      {recovery.length > 0 && (
        <div className="mt-1 max-h-52 overflow-y-auto">
          <RecoveryList
            heading={t(
              live
                ? "codexAutomation.overview.queue"
                : "codexAutomation.latestRecovery",
            )}
            results={recovery}
            threads={Object.entries(titles).map(([id, name]) => ({ id, name }))}
          />
        </div>
      )}
    </div>
  );
}

function QuotaSummary({ quota, now }: { quota: Quota; now: number }) {
  const { t, i18n } = useTranslation();
  const percent = new Intl.NumberFormat(i18n.language, {
    style: "percent",
    maximumFractionDigits: 1,
  });
  const remaining = (used: number) =>
    percent.format(Math.max(0, 100 - used) / 100);
  const reset = quota.resets_at ? new Date(quota.resets_at * 1000) : null;
  const time = reset && durationStr(reset.getTime() - now);
  return (
    <dd className="mt-1 grid gap-0.5 text-caption tabular-nums text-fg-2">
      <span>
        {t("codexAutomation.overview.quota", {
          five: remaining(quota.five_used),
          week: remaining(quota.week_used),
        })}
      </span>
      {reset && time && (
        <time
          dateTime={reset.toISOString()}
          title={reset.toLocaleString(i18n.language)}
        >
          {t("codexAutomation.overview.reset", { time })}
        </time>
      )}
    </dd>
  );
}

export function CodexAutomationStatus({
  accounts,
}: {
  accounts: AutomationAccount[];
}) {
  const { t } = useTranslation();
  const { data, dataUpdatedAt, isError, refetch, isFetching } =
    useAutomationStatus(accounts);
  if (data === null && !isError) return null;
  const name = (id: string) =>
    accounts.find((a) => a.id === id)?.login ||
    t("codexAutomation.overview.unknownAccount");
  const title = t("codexAutomation.overview.title");
  const target = data?.target;
  const active = data?.batches.filter((batch) => batch.live) ?? [];
  const live = active.length > 0;
  const activity =
    active.length === 1
      ? progressLabel(active[0].event)
      : "codexAutomation.overview.active";
  return (
    <Collapsible
      defaultOpen={false}
      role="region"
      aria-label={title}
      className="codex-status group/status grid min-w-0 gap-2.5 rounded-[8px] bg-subtle px-3.5 py-3 text-fg-1 [container-type:inline-size]"
    >
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <h3 className="min-w-0 grow text-strong font-semibold">
          <CollapsibleTrigger
            type="button"
            className="flex w-full items-center gap-1.5 rounded-control text-start focus-visible:outline focus-visible:outline-2"
          >
            <ChevronRight
              aria-hidden="true"
              className="size-4 shrink-0 text-fg-2 transition-transform group-data-[state=open]/status:rotate-90 motion-reduce:transition-none"
            />
            {title}
          </CollapsibleTrigger>
        </h3>
        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-caption">
          {data && (
            <span
              className={
                live
                  ? "text-action-text group-data-[state=open]/status:hidden"
                  : "text-fg-3"
              }
            >
              {t(live ? activity : "codexAutomation.overview.empty")}
            </span>
          )}
          <button
            type="button"
            className="rounded-control font-medium text-action-text hover:underline focus-visible:outline focus-visible:outline-2 disabled:opacity-60"
            disabled={isFetching}
            onClick={() => void refetch()}
          >
            {t(isError ? "common.retry" : "common.refresh")}
          </button>
        </div>
      </div>
      {isError && (
        <p role="status" className="text-caption text-danger-text">
          {t("codexAutomation.retrying")}
        </p>
      )}
      {!data && !isError && (
        <p role="status" className="text-caption text-fg-2">
          {t("common.loading")}
        </p>
      )}
      {data && (
        <CollapsibleContent className="grid min-w-0 gap-2.5 data-[state=closed]:hidden">
          <dl className="codex-status-accounts grid min-w-0 gap-x-5 gap-y-2">
            <div className="min-w-0">
              <dt className="text-caption text-fg-2">
                {t("codexAutomation.overview.current")}
              </dt>
              <dd className="mt-0.5 text-body font-medium [overflow-wrap:anywhere]">
                {data.current ? (
                  <bdi>{name(data.current)}</bdi>
                ) : (
                  t("codexAutomation.overview.unmanaged")
                )}
              </dd>
              {data.current && data.current_quota && (
                <QuotaSummary quota={data.current_quota} now={dataUpdatedAt} />
              )}
            </div>
            <div className="min-w-0">
              <dt className="text-caption text-fg-2">
                {t(
                  data.mode === "selected"
                    ? "codexAutomation.overview.selected"
                    : "codexAutomation.overview.preview",
                )}
              </dt>
              <dd
                className={cn(
                  "mt-0.5 text-body font-medium [overflow-wrap:anywhere]",
                  target && "text-action-text",
                )}
              >
                {target ? (
                  <bdi>{name(target.account)}</bdi>
                ) : data.mode === "unmanaged" ? (
                  t("codexAutomation.status.standby")
                ) : (
                  t(`codexAutomation.overview.${data.mode}`)
                )}
              </dd>
              {target && (
                <QuotaSummary quota={target.quota} now={dataUpdatedAt} />
              )}
            </div>
          </dl>
          {target && data.mode === "preview" && (
            <p className="text-caption text-fg-3">
              {t("codexAutomation.overview.policy")}
            </p>
          )}
          {data.issue && (
            <p role="status" className="text-caption text-warning-text">
              {data.issue === "quota_failed"
                ? `${t("codexAutomation.overview.current")} · ${t("quota.failed")}`
                : t(`codexAutomation.overview.${data.issue}`)}
            </p>
          )}
          {data.recovery_paused && (
            <p className="text-caption text-warning-text">
              {t("codexAutomation.sessionsDisabled")}
            </p>
          )}
          {data.batches.map((batch) => (
            <BatchResult key={batch.source} batch={batch} name={name} />
          ))}
        </CollapsibleContent>
      )}
    </Collapsible>
  );
}
