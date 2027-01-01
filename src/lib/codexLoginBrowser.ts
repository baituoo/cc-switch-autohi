import { invoke } from "@tauri-apps/api/core";

export const loginBrowserNames = {
  edge: "Microsoft Edge",
  chrome: "Google Chrome",
  brave: "Brave",
  firefox: "Firefox",
} as const;
export type LoginBrowser = keyof typeof loginBrowserNames;
export type BrowserPreference = "auto" | LoginBrowser;

export interface BrowserInventory {
  available: LoginBrowser[];
  automatic: LoginBrowser | null;
}

// Like the Auth Center's open-browser toggle, this is a preference on the
// current machine. It must not move with account data or cloud backups.
const KEY = "cc-switch.authCenter.codexPrivateBrowser";
let inMemory: BrowserPreference | undefined;

export function readLoginBrowser(): BrowserPreference {
  if (inMemory) return inMemory;
  try {
    const value = window.localStorage.getItem(KEY);
    if (value && Object.prototype.hasOwnProperty.call(loginBrowserNames, value))
      return value as LoginBrowser;
  } catch {
    // Storage can be disabled in the host WebView.
  }
  return "auto";
}

export function writeLoginBrowser(value: BrowserPreference) {
  try {
    if (value === "auto") window.localStorage.removeItem(KEY);
    else window.localStorage.setItem(KEY, value);
    inMemory = undefined;
  } catch {
    inMemory = value;
  }
}

export function codexLoginBrowsers() {
  return invoke<BrowserInventory>("codex_login_browsers");
}

export function openCodexPrivateLogin(
  flowId: string,
  browser: BrowserPreference,
) {
  return invoke<LoginBrowser>("open_codex_private_login", {
    flowId,
    browser: browser === "auto" ? null : browser,
  });
}
