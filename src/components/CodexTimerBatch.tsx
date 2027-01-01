import React from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { DialogFooter } from "@/components/ui/dialog";
import { fieldClass } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import type { CodexAutomationOptions } from "./CodexOauthAccountQuota";

export type AutomationAccount = { id: string; login: string };
export type BatchScope = "switch" | "send" | "all";

interface BatchProps {
  accounts: AutomationAccount[];
  accountId: string;
  initialScope: BatchScope;
  options: CodexAutomationOptions;
  threads: { id: string; name: string }[];
  effort: string;
  saving: boolean;
  message: string;
  clearMessage: () => void;
  onBack: () => void;
  onConfirm: (scope: BatchScope, accountIds: string[]) => void;
}

export function CodexTimerBatch({
  accounts,
  accountId,
  initialScope,
  options: o,
  threads,
  effort,
  saving,
  message,
  clearMessage,
  onBack,
  onConfirm,
}: BatchProps) {
  const { t } = useTranslation();
  const [scope, setScope] = React.useState(initialScope);
  const [selection, setSelection] = React.useState<string[]>([]);
  const targets = accounts.filter(({ id }) => selection.includes(id));
  const stale = targets.length !== selection.length;
  const includesSource = selection.includes(accountId);
  const send = scope !== "switch";
  const rotate = scope !== "send";
  const restart = o.rotate && o.restart;
  const proceed = restart && o.proceed;
  const threadName = (id: string) =>
    threads.find((thread) => thread.id === id)?.name ||
    (id
      ? t("codexAutomation.thread", { id: id.slice(-6) })
      : t("codexAutomation.batch.noThread"));
  const select = (ids: string[]) => {
    setSelection(ids);
    clearMessage();
  };
  return (
    <>
      <div className="min-h-0 flex-auto space-y-4 overflow-y-auto overscroll-contain px-4 py-4 min-[480px]:px-6">
        <label className="grid gap-1.5 text-strong">
          {t("codexAutomation.batch.scope")}
          <select
            className={cn(
              fieldClass,
              "h-9 font-normal dark:[color-scheme:dark]",
            )}
            value={scope}
            disabled={saving}
            onChange={(e) => {
              setScope(e.target.value as BatchScope);
              clearMessage();
            }}
          >
            <option value="switch">
              {t("codexAutomation.batch.switchOnly")}
            </option>
            <option value="send">{t("codexAutomation.batch.sendOnly")}</option>
            <option value="all">{t("codexAutomation.batch.all")}</option>
          </select>
        </label>
        <section aria-label={t("codexAutomation.batch.targets")}>
          <div className="mb-1.5 flex flex-wrap items-center gap-x-2">
            <h3 className="text-strong">
              {t("codexAutomation.batch.targets")}
            </h3>
            <span
              aria-live="polite"
              className="me-auto text-caption tabular-nums text-fg-2"
            >
              {t("codexAutomation.batch.selected", {
                selected: targets.length,
                total: accounts.length,
              })}
            </span>
            <Button
              variant="link"
              size="compact"
              className="px-1"
              disabled={
                saving || (!stale && targets.length === accounts.length)
              }
              onClick={() => select(accounts.map((a) => a.id))}
            >
              {t("codexAutomation.batch.selectAll")}
            </Button>
            <Button
              variant="link"
              size="compact"
              className="px-1"
              disabled={saving || !selection.length}
              onClick={() => select([])}
            >
              {t("codexAutomation.batch.clear")}
            </Button>
          </div>
          <div className="max-h-48 divide-y divide-border overflow-y-auto rounded-control border border-border">
            {accounts.map(({ id, login }) => {
              const checked = selection.includes(id);
              return (
                <label
                  key={id}
                  className={cn(
                    "flex min-h-10 cursor-pointer items-center gap-2.5 px-3 py-2 hover:bg-subtle",
                    checked && "bg-action-soft",
                  )}
                >
                  <input
                    type="checkbox"
                    className="size-4 shrink-0 accent-action"
                    disabled={saving}
                    checked={checked}
                    onChange={() =>
                      select(
                        checked
                          ? selection.filter((item) => item !== id)
                          : [...selection, id],
                      )
                    }
                  />
                  <span className="min-w-0 flex-1 truncate" title={login}>
                    {login}
                    {accounts.some((a) => a.id !== id && a.login === login) &&
                      " · " + id.slice(-6)}
                  </span>
                  {id === accountId && (
                    <span className="text-caption text-fg-2">
                      {t("codexAutomation.batch.editing")}
                    </span>
                  )}
                </label>
              );
            })}
          </div>
        </section>
        <section
          aria-label={t("codexAutomation.batch.preview")}
          className="space-y-2 rounded-panel bg-sidebar px-4 py-3"
        >
          <h3 className="text-strong">{t("codexAutomation.batch.preview")}</h3>
          <dl className="grid grid-cols-[minmax(0,auto)_minmax(0,1fr)] gap-x-3 gap-y-1.5 text-body leading-relaxed [overflow-wrap:anywhere]">
            {send && (
              <>
                <dt className="text-fg-2">{t("codexAutomation.schedule")}</dt>
                <dd>
                  {o.enabled
                    ? t("codexAutomation.batch.on")
                    : t("codexAutomation.batch.off")}{" "}
                  ·{" "}
                  {o.conversation
                    ? threadName(o.conversation)
                    : t("codexAutomation.batch.temporary")}
                  {o.conversation &&
                    o.switch_when_idle &&
                    " · " + t("codexAutomation.idleSwitch")}
                  {o.conversation &&
                    o.send_once &&
                    " · " + t("codexAutomation.sendOnce")}
                </dd>
                <dt className="text-fg-2">
                  {t("codexAutomation.batch.modelEffort")}
                </dt>
                <dd>
                  {o.conversation ? (
                    t("codexAutomation.desktopSettings")
                  ) : (
                    <>
                      {o.model || t("codexAutomation.autoModel")} ·{" "}
                      {effort || t("codexAutomation.batch.defaultEffort")}
                    </>
                  )}
                </dd>
                <dt className="text-fg-2">{t("codexAutomation.message")}</dt>
                <dd className="max-h-20 overflow-y-auto whitespace-pre-wrap">
                  {o.prompt.trim() || "hi"}
                </dd>
              </>
            )}
            {rotate && (
              <>
                <dt className="text-fg-2">{t("codexAutomation.autoSwitch")}</dt>
                <dd>
                  {o.rotate
                    ? t("codexAutomation.batch.on")
                    : t("codexAutomation.batch.off")}{" "}
                  ·{" "}
                  {restart
                    ? t("codexAutomation.batch.restart")
                    : t("codexAutomation.batch.noRestart")}
                </dd>
                <dt className="text-fg-2">{t("codexAutomation.target")}</dt>
                <dd>
                  {o.auto_resume
                    ? t("codexAutomation.batch.detect")
                    : threadName(o.resume)}
                </dd>
                <dt className="text-fg-2">
                  {t("codexAutomation.batch.followUp")}
                </dt>
                <dd className="max-h-20 overflow-y-auto whitespace-pre-wrap">
                  {proceed
                    ? o.resume_prompt.trim() ||
                      t("codexAutomation.batch.noPrompt")
                    : t("codexAutomation.batch.off")}
                </dd>
              </>
            )}
          </dl>
          {send && o.conversation && (
            <p className="text-caption leading-relaxed text-fg-2">
              {t(
                o.switch_when_idle
                  ? "codexAutomation.idleSwitchHint"
                  : "codexAutomation.currentOnlyHint",
              )}{" "}
              {t("codexAutomation.threadHint")}{" "}
              {o.send_once && t("codexAutomation.sendOnceHint")}
            </p>
          )}
          {rotate && proceed && (
            <p className="text-caption leading-relaxed text-fg-2">
              {t("codexAutomation.batch.desktopOnly")}
            </p>
          )}
          <p className="text-caption leading-relaxed text-warning-text">
            {[
              t("codexAutomation.batch.overwrite"),
              includesSource
                ? t("codexAutomation.batch.includesSource")
                : t("codexAutomation.batch.excludesSource"),
              rotate && proceed && t("codexAutomation.batch.contextWarning"),
              send && o.enabled && t("codexAutomation.batch.sendWarning"),
            ]
              .filter(Boolean)
              .join(" ")}
          </p>
        </section>
      </div>
      <DialogFooter className="flex-wrap border-t border-border px-4 py-3 min-[480px]:px-6">
        {(stale || message) && (
          <p
            role="alert"
            className="w-full break-words text-caption text-danger-text"
          >
            {stale ? t("codexAutomation.batch.stale") : message}
          </p>
        )}
        <Button variant="neutral" disabled={saving} onClick={onBack}>
          {t("codexAutomation.batch.back")}
        </Button>
        <Button
          disabled={saving || stale || !targets.length}
          onClick={() =>
            onConfirm(
              scope,
              targets.map((a) => a.id),
            )
          }
        >
          {saving
            ? t("codexAutomation.batch.applying")
            : t("codexAutomation.batch.apply", { count: targets.length })}
        </Button>
      </DialogFooter>
    </>
  );
}
