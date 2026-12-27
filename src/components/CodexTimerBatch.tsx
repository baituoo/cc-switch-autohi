import React from "react";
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
    (id ? "会话 " + id.slice(-6) : "尚未选择会话");
  const select = (ids: string[]) => {
    setSelection(ids);
    clearMessage();
  };
  return (
    <>
      <div className="min-h-0 flex-auto space-y-4 overflow-y-auto overscroll-contain px-4 py-4 min-[480px]:px-6">
        <label className="grid gap-1.5 text-strong">
          应用范围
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
            <option value="switch">仅切号与恢复</option>
            <option value="send">仅定时发送</option>
            <option value="all">全部设置</option>
          </select>
        </label>
        <section aria-label="目标账号">
          <div className="mb-1.5 flex flex-wrap items-center gap-x-2">
            <h3 className="text-strong">目标账号</h3>
            <span
              aria-live="polite"
              className="me-auto text-caption tabular-nums text-fg-2"
            >
              已选 {targets.length} / {accounts.length}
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
              全选
            </Button>
            <Button
              variant="link"
              size="compact"
              className="px-1"
              disabled={saving || !selection.length}
              onClick={() => select([])}
            >
              清空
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
                    <span className="text-caption text-fg-2">当前编辑</span>
                  )}
                </label>
              );
            })}
          </div>
        </section>
        <section
          aria-label="覆盖预览"
          className="space-y-2 rounded-panel bg-sidebar px-4 py-3"
        >
          <h3 className="text-strong">覆盖预览</h3>
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1.5 text-body leading-relaxed [overflow-wrap:anywhere]">
            {send && (
              <>
                <dt className="text-fg-2">定时发送</dt>
                <dd>
                  {o.enabled ? "开启" : "关闭"} ·{" "}
                  {o.conversation ? threadName(o.conversation) : "临时消息"}
                </dd>
                <dt className="text-fg-2">模型与强度</dt>
                <dd>
                  {o.model || "自动选择"} · {effort || "默认强度"}
                </dd>
                <dt className="text-fg-2">发送内容</dt>
                <dd className="max-h-20 overflow-y-auto whitespace-pre-wrap">
                  {o.prompt.trim() || "hi"}
                </dd>
              </>
            )}
            {rotate && (
              <>
                <dt className="text-fg-2">自动切号</dt>
                <dd>
                  {o.rotate ? "开启" : "关闭"} ·{" "}
                  {restart ? "重启 Codex" : "不重启"}
                </dd>
                <dt className="text-fg-2">恢复目标</dt>
                <dd>
                  {o.auto_resume
                    ? "自动识别本机所有账号的额度中断会话"
                    : threadName(o.resume)}
                </dd>
                <dt className="text-fg-2">自动续发</dt>
                <dd className="max-h-20 overflow-y-auto whitespace-pre-wrap">
                  {proceed ? o.resume_prompt.trim() || "尚未填写指令" : "关闭"}
                </dd>
              </>
            )}
          </dl>
          {rotate && proceed && (
            <p className="text-caption leading-relaxed text-fg-2">
              核对后将指令加入原会话队列，仅由 Codex
              桌面端执行，失败时不会在后台补发。
            </p>
          )}
          <p className="text-caption leading-relaxed text-warning-text">
            覆盖所选范围内的全部配置，包括已关闭的选项。
            {includesSource
              ? "当前编辑账号也会更新。"
              : "当前编辑账号保持不变。"}
            {rotate &&
              proceed &&
              "续发沿用桌面会话的模型、权限和工具，可能修改文件，并将上下文发送给新账号、消耗其额度。"}
            {send && o.enabled && "定时发送会消耗各账号的额度。"}
          </p>
        </section>
      </div>
      <DialogFooter className="flex-wrap border-t border-border px-4 py-3 min-[480px]:px-6">
        {(stale || message) && (
          <p
            role="alert"
            className="w-full break-words text-caption text-danger-text"
          >
            {stale ? "目标账号列表已变化，请清空后重新选择。" : message}
          </p>
        )}
        <Button variant="neutral" disabled={saving} onClick={onBack}>
          返回编辑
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
          {saving ? "正在应用…" : "应用到 " + targets.length + " 个账号"}
        </Button>
      </DialogFooter>
    </>
  );
}
