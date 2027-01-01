import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  accountAliasLimit,
  saveAccountAlias,
  validAccountAlias,
} from "@/lib/authAccountAliases";

interface Props {
  scope: string;
  accountId: string;
  login: string;
  initialName: string;
  onClose: () => void;
  restoreFocus: () => void;
}

export function AccountRenameDialog({
  scope,
  accountId,
  login,
  initialName,
  onClose,
  restoreFocus,
}: Props) {
  const { t } = useTranslation();
  const field = useId();
  const input = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState(initialName);
  const [failed, setFailed] = useState(false);
  const name = draft.trim();
  const valid = validAccountAlias(name);
  const changed = name !== initialName;
  const error = !valid
    ? t("authCenter.alias.invalid", { limit: accountAliasLimit })
    : failed
      ? t("authCenter.alias.failed")
      : "";

  const change = (value: string) => {
    setDraft(value);
    setFailed(false);
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        className="w-[calc(100%-2rem)] max-w-[424px] overflow-y-auto"
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          input.current?.focus();
          input.current?.select();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          restoreFocus();
        }}
      >
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (!valid || !changed) return;
            if (!saveAccountAlias(scope, accountId, name)) {
              setFailed(true);
              return;
            }
            onClose();
          }}
        >
          <DialogHeader>
            <DialogTitle>{t("authCenter.alias.rename")}</DialogTitle>
            <DialogDescription
              dir="auto"
              className="text-body [overflow-wrap:anywhere]"
            >
              {login}
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-1.5 px-6 pb-2 pt-1">
            <div className="flex items-baseline justify-between gap-3">
              <label htmlFor={field} className="text-body font-medium">
                {t("authCenter.alias.label")}
              </label>
              <span className="text-caption tabular-nums text-fg-3" aria-hidden>
                {Array.from(name).length} / {accountAliasLimit}
              </span>
            </div>
            <Input
              ref={input}
              id={field}
              autoComplete="off"
              spellCheck={false}
              dir="auto"
              className="h-9"
              value={draft}
              placeholder={t("authCenter.alias.placeholder")}
              aria-invalid={!valid}
              aria-describedby={field + "-hint"}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing && event.key === "Enter") {
                  event.preventDefault();
                }
              }}
              onChange={(event) => change(event.target.value)}
            />
            <p
              id={field + "-hint"}
              className="text-caption leading-relaxed text-fg-2"
            >
              {t("authCenter.alias.hint")}
            </p>
            {error && (
              <p role="alert" className="text-caption text-danger-text">
                {error}
              </p>
            )}
          </div>
          <DialogFooter className="flex-wrap">
            {initialName && (
              <Button
                type="button"
                variant="link"
                className="me-auto px-0"
                disabled={!draft}
                onClick={() => {
                  change("");
                  input.current?.focus();
                }}
              >
                {t("authCenter.alias.restore")}
              </Button>
            )}
            <Button type="button" variant="neutral" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={!valid || !changed}>
              {t("common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
