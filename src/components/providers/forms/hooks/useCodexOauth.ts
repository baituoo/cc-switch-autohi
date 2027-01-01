import { useRef, useState } from "react";
import { useManagedAuth } from "./useManagedAuth";
import type { CodexLoginMethod } from "@/lib/api/auth";
import {
  openCodexPrivateLogin,
  readLoginBrowser,
  type BrowserPreference,
  type LoginBrowser,
} from "@/lib/codexLoginBrowser";

// A private window uses the same OAuth flow and cancellation rules.
export type CodexLoginMode = CodexLoginMethod | "private_browser";
type LoginPage = {
  flowId: string;
  preference: BrowserPreference;
} & (
  | { state: "opened"; browser: LoginBrowser }
  | {
      state:
        | "opening"
        | "unavailable"
        | "profile"
        | "launch"
        | "expired"
        | "blocked";
    }
);

export function useCodexOauth(loginMethod: CodexLoginMode = "browser") {
  const [page, setPage] = useState<LoginPage | null>(null);
  const opening = useRef<string | null>(null);
  async function open(flowId: string, preference: BrowserPreference) {
    if (opening.current === flowId) return;
    opening.current = flowId;
    const request = { flowId, preference };
    setPage({ ...request, state: "opening" });
    try {
      const browser = await openCodexPrivateLogin(flowId, preference);
      if (opening.current === flowId)
        setPage({ ...request, state: "opened", browser });
    } catch (e) {
      if (opening.current !== flowId) return;
      const state =
        e === "unavailable" ||
        e === "profile" ||
        e === "blocked" ||
        e === "expired"
          ? e
          : "launch";
      setPage({ ...request, state });
    } finally {
      if (opening.current === flowId) opening.current = null;
    }
  }
  const auth = useManagedAuth(
    "codex_oauth",
    undefined,
    loginMethod === "private_browser" ? "browser" : loginMethod,
    loginMethod === "private_browser"
      ? {
          openLoginPage: (id) => open(id, readLoginBrowser()),
        }
      : undefined,
  );
  // Only offer a private reopen for this exact flow. If the Auth Center
  // copied the link instead, keep its original copy-only controls.
  const privateLogin =
    page && auth.isPolling && page.flowId === auth.deviceCode?.device_code
      ? { ...page, reopen: () => void open(page.flowId, page.preference) }
      : null;
  return { ...auth, privateLogin };
}
