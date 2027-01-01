import i18n from "i18next";
import zh from "@/i18n/locales/zh.json";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CodexLoginBrowserSetting } from "@/components/settings/CodexLoginBrowserSetting";
import {
  codexLoginBrowsers,
  openCodexPrivateLogin,
  readLoginBrowser,
  writeLoginBrowser,
} from "@/lib/codexLoginBrowser";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (orig) => ({
  ...(await orig<typeof import("@tauri-apps/api/core")>()),
  invoke,
}));

const storage = "cc-switch.authCenter.codexPrivateBrowser";

describe("per-device browser for ChatGPT private sign-in", () => {
  let scrollIntoViewDescriptor: PropertyDescriptor | undefined;

  beforeEach(() => {
    i18n.addResourceBundle(
      "zh",
      "translation",
      {
        authCenter: { openBrowser: zh.authCenter.openBrowser },
        codexOauth: {
          loginMethod: zh.codexOauth.loginMethod,
          privateBrowser: zh.codexOauth.privateBrowser,
          browserLogin: zh.codexOauth.browserLogin,
          deviceCodeLogin: zh.codexOauth.deviceCodeLogin,
        },
      },
      true,
      true,
    );
    invoke
      .mockReset()
      .mockResolvedValue({ available: ["edge", "chrome"], automatic: "edge" });
    writeLoginBrowser("auto");
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    scrollIntoViewDescriptor = Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      "scrollIntoView",
    );
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value: vi.fn(),
    });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    writeLoginBrowser("auto");
    if (scrollIntoViewDescriptor) {
      Object.defineProperty(
        HTMLElement.prototype,
        "scrollIntoView",
        scrollIntoViewDescriptor,
      );
    } else {
      Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
    }
  });
  it("selects an installed browser, remembers it locally, and can reset to automatic", async () => {
    const user = userEvent.setup();
    const trigger = () =>
      screen.getByRole("combobox", { name: "ChatGPT 隐私登录浏览器" });
    const first = render(<CodexLoginBrowserSetting />);
    await waitFor(() => expect(trigger()).toHaveTextContent("自动选择 · Edge"));
    await user.click(trigger());
    expect(
      screen.getByRole("option", { name: "Microsoft Edge" }),
    ).toBeVisible();
    expect(screen.queryByRole("option", { name: "Firefox" })).toBeNull();
    await user.click(screen.getByRole("option", { name: "Google Chrome" }));
    expect(readLoginBrowser()).toBe("chrome");
    first.unmount();
    render(<CodexLoginBrowserSetting />);
    await waitFor(() => expect(trigger()).toHaveTextContent("Google Chrome"));
    await user.click(trigger());
    await user.click(await screen.findByRole("option", { name: /自动选择/ }));
    expect(readLoginBrowser()).toBe("auto");
    expect(localStorage.getItem(storage)).toBeNull();
  });
  it("preserves a previously selected browser if uninstalled and warns instead of silently replacing it", async () => {
    writeLoginBrowser("firefox");
    render(<CodexLoginBrowserSetting />);
    expect(await screen.findByText(/找不到可用的隐私浏览器/)).toBeVisible();
    expect(screen.getByRole("combobox")).toHaveTextContent("Firefox");
    expect(readLoginBrowser()).toBe("firefox");
  });
  it("explains why the selected browser will not launch in copy-only mode", async () => {
    const key = "cc-switch.authCenter.openBrowser";
    localStorage.setItem(key, "0");
    try {
      render(<CodexLoginBrowserSetting />);
      expect(
        await screen.findByText(/当前只复制登录链接.*登录时自动打开浏览器/),
      ).toBeVisible();
      await waitFor(() =>
        expect(screen.getByRole("combobox")).toHaveTextContent(
          "自动选择 · Edge",
        ),
      );
      expect(localStorage.getItem(key)).toBe("0");
    } finally {
      localStorage.removeItem(key);
    }
  });
  it("shows a usable fallback when detection fails", async () => {
    invoke.mockRejectedValueOnce(new Error("unavailable"));
    render(<CodexLoginBrowserSetting />);
    expect(await screen.findByText(/或使用设备代码登录/)).toBeVisible();
    expect(screen.getByRole("combobox")).toHaveTextContent("自动选择");
  });
  it("limits IPC to an opaque login flow and a supported browser id", async () => {
    await codexLoginBrowsers();
    expect(invoke).toHaveBeenCalledWith("codex_login_browsers");
    await openCodexPrivateLogin("browser:flow", "auto");
    expect(invoke).toHaveBeenLastCalledWith("open_codex_private_login", {
      flowId: "browser:flow",
      browser: null,
    });
    await openCodexPrivateLogin("browser:2", "brave");
    expect(invoke).toHaveBeenLastCalledWith("open_codex_private_login", {
      flowId: "browser:2",
      browser: "brave",
    });
    for (const junk of [
      "constructor",
      "__proto__",
      "custom.exe",
      "C:\\other.exe",
      "edge --extra",
    ]) {
      localStorage.setItem(storage, junk);
      expect(readLoginBrowser()).toBe("auto");
    }
  });
  it("keeps the selection for this session if local storage is unavailable", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("disabled");
    });
    writeLoginBrowser("edge");
    expect(readLoginBrowser()).toBe("edge");
  });
});
