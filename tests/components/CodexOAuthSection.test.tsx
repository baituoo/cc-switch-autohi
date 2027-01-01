import i18n from "i18next";
import zh from "@/i18n/locales/zh.json";
import { useState } from "react";
import { saveAccountAlias } from "@/lib/authAccountAliases";
import { QueryClientProvider } from "@tanstack/react-query";
import {
  render,
  screen,
  waitFor,
  within,
  fireEvent,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodexOAuthSection } from "@/components/providers/forms/CodexOAuthSection";
import { AuthCenterPanel } from "@/components/settings/AuthCenterPanel";
import { createTestQueryClient } from "../utils/testQueryClient";

const mocks = vi.hoisted(() => ({
  useCodexOauth: vi.fn(),
  renderAccountQuota: vi.fn(),
  accountUsers: vi.fn(),
  providersByApp: { codex: {} as Record<string, unknown> },
}));

vi.mock("@/lib/query/accountPlans", () => ({
  useAccountQuotaPlans: () => ({}),
}));

vi.mock("@/components/providers/forms/hooks/useManagedAccountUsers", () => ({
  useManagedAccountUsers: () => mocks.accountUsers,
  useManagedAccountDirectory: () => ({
    accountUsers: mocks.accountUsers,
    providersByApp: mocks.providersByApp,
  }),
}));

vi.mock("@/components/providers/forms/hooks/useCodexOauth", () => ({
  useCodexOauth: mocks.useCodexOauth,
}));

vi.mock("@/components/CodexOauthAccountQuota", () => ({
  default: (props: {
    accountId: string;
    login: string;
    accounts: { id: string; login: string }[];
  }) => {
    mocks.renderAccountQuota(props);
    return <div data-testid="account-quota">{props.accountId}</div>;
  },
}));

vi.mock("@/components/CodexAutomationStatus", () => ({
  CodexAutomationStatus: ({
    accounts,
  }: {
    accounts: { id: string; login: string }[];
  }) => (
    <div
      data-testid="automation-status"
      title={accounts.map((a) => a.login).join(",")}
    >
      {accounts.map((a) => a.id).join(",")}
    </div>
  ),
}));

vi.mock("@/components/providers/forms/CopilotAuthSection", () => ({
  CopilotAuthSection: () => <div />,
}));

vi.mock("@/components/providers/forms/ClaudeOfficialSection", () => ({
  ClaudeOfficialSection: () => <div />,
}));

vi.mock("@/components/providers/forms/XaiOAuthSection", () => ({
  XaiOAuthSection: () => <div />,
}));

vi.mock("@/components/providers/forms/AgyOAuthSection", () => ({
  AgyOAuthSection: () => <div />,
}));

vi.mock("@/components/providers/KimiAccountLogin", () => ({
  KimiAccountLogin: () => <div />,
}));
vi.mock("@/components/providers/forms/CodebuddyAccountSection", () => ({
  CodebuddyAccountSection: () => <div />,
}));

vi.mock("@/components/settings/auth/WorkBuddyAccountSection", () => ({
  WorkBuddyAccountSection: () => <div />,
}));

vi.mock("@/components/settings/auth/AutoQuotaToggle", () => ({
  AutoQuotaToggle: () => null,
}));
vi.mock("@/components/providers/DshAccount", () => ({
  DshAccountLogin: () => <div />,
}));
vi.mock("@/components/providers/forms/StepcodeAccountSection", () => ({
  StepcodeAccountSection: () => <div />,
}));

describe("CodexOAuthSection", () => {
  let scrollIntoViewDescriptor: PropertyDescriptor | undefined;

  beforeEach(() => {
    i18n.addResourceBundle(
      "zh",
      "translation",
      {
        authCenter: { alias: zh.authCenter.alias },
        common: { save: zh.common.save, cancel: zh.common.cancel },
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
    scrollIntoViewDescriptor = Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      "scrollIntoView",
    );
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value: vi.fn(),
    });
    localStorage.removeItem("cc-switch.authCenter.aliases.v1.chatgpt");
    mocks.providersByApp.codex = {};
    mocks.accountUsers.mockReset();
    mocks.accountUsers.mockReturnValue([]);
    mocks.useCodexOauth.mockReturnValue({
      accounts: [
        {
          id: "account-1",
          provider: "codex_oauth",
          login: "user@example.com",
          avatar_url: null,
          authenticated_at: 0,
          is_default: true,
          github_domain: "",
          reauth_required: false,
          requires_reauth: false,
        },
        {
          id: "account-2",
          provider: "codex_oauth",
          login: "second@example.com",
          avatar_url: null,
          authenticated_at: 1,
          is_default: false,
          github_domain: "",
          reauth_required: false,
          requires_reauth: false,
        },
      ],
      defaultAccountId: "account-1",
      isStatusSuccess: true,
      isStatusError: false,
      hasAnyAccount: true,
      pollingState: "idle",
      deviceCode: null,
      error: null,
      isPolling: false,
      isAddingAccount: false,
      isRemovingAccount: false,
      isSettingDefaultAccount: false,
      addAccount: vi.fn(),
      reauthAccount: vi.fn(),
      retryAuth: vi.fn(),
      removeAccount: vi.fn(),
      setDefaultAccount: vi.fn(),
      cancelAuth: vi.fn(),
      logout: vi.fn(),
      refetchStatus: vi.fn(),
    });
  });

  afterEach(() => {
    localStorage.removeItem("cc-switch.authCenter.aliases.v1.chatgpt");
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

  it("shows the workspace name after an email shared by several accounts", async () => {
    const auth = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...auth,
      accounts: [
        { ...auth.accounts[0], workspace_name: "Acme" },
        { ...auth.accounts[1], login: "user@example.com" },
      ],
    });

    const { unmount } = render(
      <QueryClientProvider client={createTestQueryClient()}>
        <CodexOAuthSection />
      </QueryClientProvider>,
    );
    expect(screen.getByText("user@example.com · Acme")).toBeInTheDocument();
    expect(screen.getByText("user@example.com")).toBeInTheDocument();
    unmount();

    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <CodexOAuthSection
          mode="select"
          selectedAccountId="account-1"
          onAccountSelect={vi.fn()}
        />
      </QueryClientProvider>,
    );
    await userEvent.click(screen.getByRole("combobox"));
    expect(
      screen.getByRole("option", { name: "user@example.com · Acme" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("option", { name: "user@example.com" }),
    ).toBeInTheDocument();
  });

  it("does not render account quota by default", () => {
    render(<CodexOAuthSection />);

    expect(mocks.renderAccountQuota).not.toHaveBeenCalled();
    expect(screen.queryByTestId("account-quota")).not.toBeInTheDocument();
    expect(screen.queryByTestId("automation-status")).not.toBeInTheDocument();
  });

  it("renders account quota in Auth Center", () => {
    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <AuthCenterPanel />
      </QueryClientProvider>,
    );

    expect(mocks.renderAccountQuota).toHaveBeenCalledWith(
      expect.objectContaining({ accountId: "account-1" }),
    );
    expect(mocks.renderAccountQuota).toHaveBeenCalledWith(
      expect.objectContaining({ accountId: "account-2" }),
    );
    expect(screen.getByTestId("automation-status")).toHaveTextContent(
      "account-1,account-2",
    );
    expect(
      screen.getAllByTestId("account-quota").map((quota) => quota.textContent),
    ).toEqual(["account-1", "account-2"]);
  });

  it("keeps workspace names in the switch preview and batch settings without changing IDs", () => {
    const auth = mocks.useCodexOauth();
    const login = "shared@example.com";
    mocks.useCodexOauth.mockReturnValue({
      ...auth,
      accounts: [
        { ...auth.accounts[0], login, workspace_name: "Acme" },
        { ...auth.accounts[1], login, workspace_name: "Team B" },
        {
          ...auth.accounts[1],
          id: "expired",
          login,
          workspace_name: "Old",
          reauth_required: true,
        },
      ],
    });

    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <CodexOAuthSection showAccountQuota />
      </QueryClientProvider>,
    );

    const eligible = [
      { id: "account-1", login: "shared@example.com · Acme" },
      { id: "account-2", login: "shared@example.com · Team B" },
    ];
    for (const account of eligible) {
      expect(mocks.renderAccountQuota).toHaveBeenCalledWith({
        accountId: account.id,
        login: account.login,
        accounts: eligible,
      });
    }
    expect(screen.getByTestId("automation-status")).toHaveAttribute(
      "title",
      "shared@example.com · Acme,shared@example.com · Team B,shared@example.com · Old",
    );
    expect(screen.getAllByTestId("account-quota")).toHaveLength(2);
  });

  it("follows dragged Codex cards for rows, batch targets and status without moving the default first", () => {
    const card = (id: string, accountId: string, sortIndex: number) => ({
      id,
      name: id,
      sortIndex,
      meta: {
        authBinding: {
          source: "managed_account",
          authProvider: "codex_oauth",
          accountId,
        },
      },
    });
    mocks.providersByApp.codex = {
      one: card("one", "account-1", 3),
      two: card("two", "account-2", 0),
    };
    const { rerender } = render(<CodexOAuthSection showAccountQuota />);
    const ids = () =>
      screen.getAllByTestId("account-quota").map((x) => x.textContent);
    expect(ids()).toEqual(["account-2", "account-1"]);
    expect(screen.getByTestId("automation-status")).toHaveTextContent(
      "account-2,account-1",
    );
    expect(mocks.renderAccountQuota).toHaveBeenCalledWith(
      expect.objectContaining({
        accountId: "account-2",
        accounts: [
          { id: "account-2", login: "second@example.com" },
          { id: "account-1", login: "user@example.com" },
        ],
      }),
    );
    mocks.providersByApp.codex = {
      one: card("one", "account-1", 0),
      two: card("two", "account-2", 3),
    };
    rerender(<CodexOAuthSection showAccountQuota />);
    expect(ids()).toEqual(["account-1", "account-2"]);
  });

  it("lets each workspace keep its own nickname and retains the original login for checks and batch selection", async () => {
    const user = userEvent.setup();
    const auth = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...auth,
      accounts: auth.accounts.map((a: { id: string }) => ({
        ...a,
        login: "same@example.com",
        workspace_name: a.id === "account-1" ? "Studio" : "Lab",
      })),
    });
    const renamed = "设计主号";
    const login = "same@example.com · Studio";
    const second = "same@example.com · Lab";
    const begin = async (label: string) => {
      await user.click(
        screen.getByRole("button", { name: label + " 的更多操作" }),
      );
      await user.click(
        await screen.findByRole("menuitem", { name: "重命名账号" }),
      );
      const dialog = await screen.findByRole("dialog", { name: "重命名账号" });
      return within(dialog);
    };
    const page = render(<CodexOAuthSection showAccountQuota />);
    const form = await begin(login);
    expect(form.getByText(login)).toBeVisible();
    const box = form.getByRole("textbox", { name: "账号备注名" });
    await waitFor(() => expect(box).toHaveFocus());
    await user.type(box, "  " + renamed + "  ");
    await user.keyboard("{Enter}");
    expect(await screen.findByText(renamed)).toBeVisible();
    expect(screen.getByText(login)).toBeVisible();
    expect(screen.getByText(second)).toBeVisible();
    const full = renamed + " · " + login;
    expect(screen.getByTestId("automation-status")).toHaveAttribute(
      "title",
      full + "," + second,
    );
    expect(mocks.renderAccountQuota).toHaveBeenCalledWith({
      accountId: "account-1",
      login: full,
      accounts: [
        { id: "account-1", login: full },
        { id: "account-2", login: second },
      ],
    });
    expect(auth.setDefaultAccount).not.toHaveBeenCalled();
    expect(auth.removeAccount).not.toHaveBeenCalled();
    expect(auth.reauthAccount).not.toHaveBeenCalled();
    page.unmount();
    render(<CodexOAuthSection showAccountQuota />);
    expect(screen.getByText(renamed)).toBeVisible();
    const other = await begin(second);
    await user.type(other.getByRole("textbox"), "备用");
    await user.keyboard("{Escape}");
    expect(screen.queryByText("备用")).toBeNull();
    const again = await begin(full);
    await user.click(again.getByRole("button", { name: "恢复原名" }));
    await user.click(again.getByRole("button", { name: "保存" }));
    expect(screen.queryByText(renamed)).toBeNull();
    expect(
      screen.getByRole("button", { name: login + " 的更多操作" }),
    ).toBeVisible();
    expect(screen.getByTestId("automation-status")).toHaveAttribute(
      "title",
      login + "," + second,
    );
    expect(
      localStorage.getItem("cc-switch.authCenter.aliases.v1.chatgpt"),
    ).toBeNull();
  });

  it("keeps login and existing aliases on validation and storage errors", async () => {
    const user = userEvent.setup();
    saveAccountAlias("chatgpt", "account-2", "组内备用");
    render(<CodexOAuthSection />);
    await user.click(
      screen.getByRole("button", { name: "user@example.com 的更多操作" }),
    );
    await user.click(
      await screen.findByRole("menuitem", { name: "重命名账号" }),
    );
    const dialog = within(
      await screen.findByRole("dialog", { name: "重命名账号" }),
    );
    const box = dialog.getByRole("textbox");
    fireEvent.change(box, { target: { value: "名".repeat(33) } });
    expect(dialog.getByRole("alert")).toHaveTextContent("32");
    expect(dialog.getByRole("button", { name: "保存" })).toBeDisabled();
    fireEvent.change(box, { target: { value: "工作用" } });
    const writer = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(() => {
        throw new Error("blocked");
      });
    try {
      await user.click(dialog.getByRole("button", { name: "保存" }));
      expect(dialog.getByRole("alert")).toHaveTextContent("无法保存");
      expect(box).toHaveValue("工作用");
    } finally {
      writer.mockRestore();
    }
    await user.click(dialog.getByRole("button", { name: "保存" }));
    expect(await screen.findByText("工作用")).toBeVisible();
    expect(screen.getByText("组内备用")).toBeVisible();
  });

  it("uses aliases only for display in binding and reauthentication", async () => {
    const user = userEvent.setup();
    const auth = mocks.useCodexOauth();
    saveAccountAlias("chatgpt", "account-2", "第二个");
    const onAccountSelect = vi.fn();
    const view = render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="account-2"
        onAccountSelect={onAccountSelect}
      />,
    );
    expect(screen.getByRole("combobox")).toHaveTextContent(
      "第二个 · second@example.com",
    );
    expect(onAccountSelect).not.toHaveBeenCalled();
    view.rerender(<CodexOAuthSection />);
    await user.click(
      screen.getByRole("button", {
        name: "第二个 · second@example.com 的更多操作",
      }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "重新登录" }));
    expect(auth.reauthAccount).toHaveBeenCalledWith("account-2");
  });

  it("shows how many providers use each account", () => {
    mocks.accountUsers.mockImplementation((ids: string[]) =>
      ids.includes("account-1")
        ? [
            {
              appId: "claude",
              providerId: "p1",
              name: "ChatGPT A",
              viaDefault: false,
            },
            {
              appId: "codex",
              providerId: "p2",
              name: "OpenAI Official",
              viaDefault: false,
            },
          ]
        : [],
    );
    render(<CodexOAuthSection />);

    // 只有在用的账号才写，0 个不显示
    expect(screen.getAllByText("2 个供应商在用")).toHaveLength(1);
  });

  it("asks before removing an account and names the affected providers", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    mocks.accountUsers.mockImplementation((ids: string[]) =>
      ids.includes("account-1")
        ? [
            {
              appId: "claude",
              providerId: "p1",
              name: "ChatGPT A",
              viaDefault: false,
            },
            {
              appId: "claude-desktop",
              providerId: "p3",
              name: "ChatGPT Desktop",
              viaDefault: true,
            },
          ]
        : [],
    );
    render(<CodexOAuthSection />);

    // 删除收进账号行的 ⋯
    await user.click(
      screen.getByRole("button", { name: "user@example.com 的更多操作" }),
    );
    await user.click(
      await screen.findByRole("menuitem", { name: "删除账号…" }),
    );
    expect(authResult.removeAccount).not.toHaveBeenCalled();

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("删除账号「user@example.com」？");
    // 指定了这个账号的会坏；跟着默认账号的（还有别的账号）改用新的默认账号
    expect(dialog).toHaveTextContent(
      "这些供应商会无法使用，直到重新登录或改选别的账号：",
    );
    expect(dialog).toHaveTextContent("Claude Code：ChatGPT A");
    expect(dialog).toHaveTextContent(
      "这些供应商用的是默认账号，删除后改用新的默认账号：",
    );
    expect(dialog).toHaveTextContent("Claude Desktop：ChatGPT Desktop");

    const confirm = screen.getByRole("button", { name: "删除账号" });
    expect(confirm.className).toContain("bg-danger");
    await user.click(confirm);
    expect(authResult.removeAccount).toHaveBeenCalledWith("account-1");
  });

  it("has no remove-all entry in the header with several accounts", () => {
    render(<CodexOAuthSection />);

    // 标题行只有「添加账号」，删账号只走每一行自己的 ⋯
    expect(
      screen.queryByRole("button", { name: /注销所有账号|删除全部/ }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "ChatGPT 的更多操作" }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "添加账号" }),
    ).toBeInTheDocument();
  });

  it("reauthenticates the selected legacy account in place", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    const reauthAccount = vi.fn();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      reauthAccount,
      accounts: [
        {
          ...authResult.accounts[0],
          reauth_required: true,
        },
      ],
    });

    render(<CodexOAuthSection />);
    // 需要重新登录的账号：徽标 + 原因写在第二行，额度不显示
    expect(screen.getByText("需要重新登录")).toBeInTheDocument();
    expect(screen.getByText("id_token")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "重新登录" }));

    expect(reauthAccount).toHaveBeenCalledWith("account-1");
    expect(authResult.addAccount).not.toHaveBeenCalled();
  });

  it("allows an existing account to reauthenticate in place", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    const reauthAccount = vi.fn();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      reauthAccount,
      accounts: [authResult.accounts[0]],
    });

    render(<CodexOAuthSection />);
    // 正常账号的「重新登录」在 ⋯ 里
    expect(
      screen.queryByRole("button", { name: "重新登录" }),
    ).not.toBeInTheDocument();
    await user.click(
      screen.getByRole("button", { name: "user@example.com 的更多操作" }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "重新登录" }));

    expect(reauthAccount).toHaveBeenCalledWith("account-1");
  });

  it("sets another account as default from its menu", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    render(<CodexOAuthSection />);

    // 默认账号的 ⋯ 里没有「设为默认」
    await user.click(
      screen.getByRole("button", { name: "user@example.com 的更多操作" }),
    );
    expect(
      screen.queryByRole("menuitem", { name: "设为默认" }),
    ).not.toBeInTheDocument();
    await user.keyboard("{Escape}");

    await user.click(
      screen.getByRole("button", { name: "second@example.com 的更多操作" }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "设为默认" }));
    expect(authResult.setDefaultAccount).toHaveBeenCalledWith("account-2");
  });

  it("shows the device code while waiting for authorization", () => {
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      pollingState: "polling",
      isPolling: true,
      isAddingAccount: true,
      deviceCode: {
        provider: "codex_oauth",
        device_code: "dc",
        user_code: "7KQP-3XRD",
        verification_uri: "https://auth.openai.com/codex/device",
        expires_in: 900,
        interval: 5,
      },
    });
    render(<CodexOAuthSection />);

    expect(
      screen.getByText("添加 ChatGPT 账号 · 等待授权中…"),
    ).toBeInTheDocument();
    expect(screen.getByText("7KQP-3XRD")).toBeInTheDocument();
    // 同一组正在登录时，「添加账号」不能再点，原因指向等待块
    const add = screen.getByRole("button", { name: "添加账号" });
    expect(add).toHaveAttribute("aria-disabled", "true");
    expect(add).toHaveAttribute("aria-describedby", "auth-pending-chatgpt");
  });

  it("defaults to private sign-in on Windows with ordinary and device-code options intact", async () => {
    const platform = await import("@/lib/platform");
    const windows = vi.spyOn(platform, "isWindows").mockReturnValue(true);
    try {
      const user = userEvent.setup();
      render(<CodexOAuthSection />);
      const trigger = screen.getByRole("combobox", { name: "登录方式" });
      expect(trigger).toHaveTextContent("隐私浏览器登录");
      expect(mocks.useCodexOauth).toHaveBeenLastCalledWith("private_browser");
      await user.click(trigger);
      expect(
        screen.getByRole("option", { name: "隐私浏览器登录" }),
      ).toHaveAttribute("aria-selected", "true");
      await user.click(screen.getByRole("option", { name: "浏览器登录" }));
      expect(mocks.useCodexOauth).toHaveBeenLastCalledWith("browser");
      await user.click(trigger);
      await user.click(screen.getByRole("option", { name: "设备代码登录" }));
      expect(mocks.useCodexOauth).toHaveBeenLastCalledWith("device_code");
    } finally {
      windows.mockRestore();
    }
  });

  it("leaves the original login methods on unsupported platforms", async () => {
    const platform = await import("@/lib/platform");
    const windows = vi.spyOn(platform, "isWindows").mockReturnValue(false);
    try {
      render(<CodexOAuthSection />);
      const trigger = screen.getByRole("combobox", { name: "登录方式" });
      expect(trigger).toHaveTextContent("浏览器登录");
      await userEvent.click(trigger);
      expect(
        screen.queryByRole("option", { name: "隐私浏览器登录" }),
      ).not.toBeInTheDocument();
      expect(
        screen.getByRole("option", { name: "设备代码登录" }),
      ).toBeVisible();
    } finally {
      windows.mockRestore();
    }
  });

  it("reopens a private window without handing the login URL to the ordinary browser", async () => {
    const { settingsApi } = await import("@/lib/api");
    const ordinary = vi.spyOn(settingsApi, "openExternal").mockResolvedValue();
    const reopen = vi.fn();
    const auth = mocks.useCodexOauth();
    const polling = {
      ...auth,
      isPolling: true,
      isAddingAccount: true,
      pollingState: "polling",
      deviceCode: {
        provider: "codex_oauth",
        device_code: "browser:flow",
        user_code: "",
        verification_uri: "https://example.invalid/authorize",
      },
    };
    try {
      mocks.useCodexOauth.mockReturnValue({
        ...polling,
        privateLogin: { state: "opening", reopen },
      });
      const { rerender } = render(<CodexOAuthSection />);
      const button = () =>
        screen.getByRole("button", { name: "重新打开隐私窗口" });
      expect(button()).toBeDisabled();
      expect(screen.getByRole("combobox", { name: "登录方式" })).toBeDisabled();
      mocks.useCodexOauth.mockReturnValue({
        ...polling,
        privateLogin: { state: "opened", browser: "edge", reopen },
      });
      rerender(<CodexOAuthSection />);
      expect(
        screen.getByText(/Microsoft Edge.*独立隐私窗口/),
      ).toBeInTheDocument();
      await userEvent.click(button());
      expect(reopen).toHaveBeenCalledOnce();
      mocks.useCodexOauth.mockReturnValue({
        ...polling,
        privateLogin: { state: "launch", reopen },
      });
      rerender(<CodexOAuthSection />);
      expect(screen.getByText(/隐私窗口未能启动/)).toBeInTheDocument();
      expect(
        screen.getByRole("button", { name: "复制登录链接" }),
      ).toBeEnabled();
      expect(screen.queryByText(/已在浏览器打开/)).not.toBeInTheDocument();
      expect(ordinary).not.toHaveBeenCalled();
    } finally {
      ordinary.mockRestore();
    }
  });

  it("reopens browser login without showing device-code controls", async () => {
    const { settingsApi } = await import("@/lib/api");
    const openExternal = vi
      .spyOn(settingsApi, "openExternal")
      .mockResolvedValue();
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      pollingState: "polling",
      isPolling: true,
      isAddingAccount: true,
      deviceCode: {
        provider: "codex_oauth",
        device_code: "browser:flow",
        user_code: "",
        verification_uri:
          "https://auth.openai.com/oauth/authorize?state=fixture",
        expires_in: 900,
        interval: 1,
      },
    });
    try {
      render(<CodexOAuthSection />);
      expect(
        screen.getByText(/已在浏览器打开 ChatGPT 的登录页/),
      ).toBeInTheDocument();
      expect(
        screen.queryByText("在浏览器中输入验证码："),
      ).not.toBeInTheDocument();
      expect(
        screen.queryByRole("button", { name: "复制验证码" }),
      ).not.toBeInTheDocument();
      expect(
        screen.getAllByRole("button", { name: "重新打开登录页" }),
      ).toHaveLength(1);
      await userEvent.click(
        screen.getByRole("button", { name: "重新打开登录页" }),
      );
      expect(openExternal).toHaveBeenCalledWith(
        "https://auth.openai.com/oauth/authorize?state=fixture",
      );
    } finally {
      openExternal.mockRestore();
    }
  });

  it("selects a specific account when multiple accounts are managed", async () => {
    const user = userEvent.setup();
    const onAccountSelect = vi.fn();
    const ControlledSection = () => {
      const [selectedAccountId, setSelectedAccountId] = useState<string | null>(
        "account-1",
      );
      return (
        <CodexOAuthSection
          mode="select"
          selectedAccountId={selectedAccountId}
          onAccountSelect={(accountId) => {
            onAccountSelect(accountId);
            setSelectedAccountId(accountId);
          }}
        />
      );
    };
    render(<ControlledSection />);

    await user.click(screen.getByRole("combobox"));
    await user.click(
      await screen.findByRole("option", { name: /second@example\.com/ }),
    );

    expect(onAccountSelect).toHaveBeenCalledWith("account-2");
    expect(screen.getByRole("combobox")).toHaveTextContent(
      "second@example.com",
    );
  });

  it("locks the native card to the current Codex login", async () => {
    const user = userEvent.setup();
    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId={null}
        onAccountSelect={vi.fn()}
        noneOptionLabel="Use Codex current login"
        nativeLoginOnly
      />,
    );

    const selector = screen.getByRole("combobox");
    expect(selector).toBeDisabled();
    expect(selector).toHaveTextContent("Use Codex current login");
    await user.click(selector);
    expect(
      screen.queryByRole("option", { name: /user@example\.com/ }),
    ).not.toBeInTheDocument();
  });

  it("requires a managed account on managed Official cards", async () => {
    const user = userEvent.setup();
    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="account-1"
        onAccountSelect={vi.fn()}
        noneOptionLabel="Use Codex current login"
        allowUnboundSelection={false}
      />,
    );

    await user.click(screen.getByRole("combobox"));
    expect(
      screen.queryByRole("option", { name: "Use Codex current login" }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("option", { name: /second@example\.com/ }),
    ).toBeInTheDocument();
  });

  it("shows a disabled account prompt before a managed account is selected", () => {
    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId={null}
        onAccountSelect={vi.fn()}
        allowUnboundSelection={false}
      />,
    );

    const accountPlaceholder = screen.getByText("请选择登录方式");
    expect(accountPlaceholder.parentElement).toHaveClass(
      "text-sm",
      "font-normal",
      "text-fg-2",
    );
  });

  it("does not default a new Official card to the current Codex login", async () => {
    const user = userEvent.setup();
    const onAccountSelect = vi.fn();
    const onSelectionConfirmed = vi.fn();
    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId={null}
        onAccountSelect={onAccountSelect}
        onSelectionConfirmed={onSelectionConfirmed}
        noneOptionLabel="Follow Codex login"
        noneOptionDescription="The account changes with the current Codex CLI login"
        allowUnboundSelection
        requireExplicitSelection
        onManageAccounts={vi.fn()}
      />,
    );

    expect(screen.getByRole("combobox")).toHaveTextContent("请选择登录方式");

    await user.click(screen.getByRole("combobox"));
    const optionLabels = (await screen.findAllByRole("option")).map(
      (option) => option.textContent,
    );
    const manageOptionIndex = optionLabels.findIndex((label) =>
      label?.includes("添加或管理 ChatGPT 账号"),
    );
    const nativeOptionIndex = optionLabels.findIndex((label) =>
      label?.includes("Follow Codex login"),
    );

    expect(optionLabels.indexOf("user@example.com")).toBeLessThan(
      manageOptionIndex,
    );
    expect(manageOptionIndex).toBeLessThan(nativeOptionIndex);
    expect(nativeOptionIndex).toBe(optionLabels.length - 1);
    expect(
      document.querySelectorAll('[data-account-divider="true"]'),
    ).toHaveLength(2);

    await user.click(
      await screen.findByRole("option", { name: /Follow Codex login/ }),
    );

    expect(onSelectionConfirmed).toHaveBeenCalledTimes(1);
    expect(onAccountSelect).toHaveBeenCalledWith(null);
  });

  it("keeps an offline unbound choice available when account status fails", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: [],
      isStatusSuccess: false,
      isStatusError: true,
      hasAnyAccount: false,
    });
    const onAccountSelect = vi.fn();
    const onSelectionConfirmed = vi.fn();

    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId={null}
        onAccountSelect={onAccountSelect}
        onSelectionConfirmed={onSelectionConfirmed}
        noneOptionLabel="Follow Codex login"
        allowUnboundSelection
        allowUnboundSelectionWithoutStatus
        requireExplicitSelection
      />,
    );

    expect(screen.getByRole("alert")).toBeInTheDocument();
    await user.click(screen.getByRole("combobox"));
    await user.click(
      await screen.findByRole("option", { name: "Follow Codex login" }),
    );
    expect(onAccountSelect).toHaveBeenCalledWith(null);
    expect(onSelectionConfirmed).toHaveBeenCalledOnce();
  });

  it("does not label a retained managed binding as native login when status fails", () => {
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: [],
      isStatusSuccess: false,
      isStatusError: true,
      hasAnyAccount: false,
    });

    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="account-1"
        onAccountSelect={vi.fn()}
        noneOptionLabel="Follow Codex login"
        allowUnboundSelection
        allowUnboundSelectionWithoutStatus
      />,
    );

    expect(screen.getByRole("combobox")).toHaveTextContent("无法读取账号信息");
    expect(screen.getByRole("combobox")).not.toHaveTextContent(
      "Follow Codex login",
    );
  });

  it("keeps a retained managed binding in loading state while status is pending", () => {
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: [],
      isStatusSuccess: false,
      isStatusError: false,
      hasAnyAccount: false,
    });

    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="account-1"
        onAccountSelect={vi.fn()}
        noneOptionLabel="Follow Codex login"
        allowUnboundSelection
        allowUnboundSelectionWithoutStatus
      />,
    );

    expect(screen.getByRole("combobox")).toHaveTextContent("正在加载账号…");
    expect(screen.getByRole("combobox")).not.toHaveTextContent(
      "Follow Codex login",
    );
  });

  it("labels a missing managed binding as unavailable after status loads", () => {
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: [],
      isStatusSuccess: true,
      isStatusError: false,
      hasAnyAccount: false,
    });

    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="account-1"
        onAccountSelect={vi.fn()}
        noneOptionLabel="Follow Codex login"
        allowUnboundSelection
      />,
    );

    expect(screen.getByRole("combobox")).toHaveTextContent("绑定的账号不可用");
    expect(screen.getByRole("combobox")).not.toHaveTextContent(
      "Follow Codex login",
    );
  });

  it("truncates a long account login while preserving its full text", async () => {
    const user = userEvent.setup();
    const longLogin =
      "a-very-long-personal-account-name-that-must-not-expand-the-card@example.com";
    const authResult = mocks.useCodexOauth();
    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: [
        {
          ...authResult.accounts[0],
          id: "long-account",
          login: longLogin,
        },
      ],
      defaultAccountId: "long-account",
    });

    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId="long-account"
        onAccountSelect={vi.fn()}
      />,
    );

    expect(screen.getByTitle(longLogin)).toHaveClass("truncate");
    expect(screen.getByRole("combobox")).toHaveTextContent(longLogin);

    await user.click(screen.getByRole("combobox"));
    const option = await screen.findByRole("option", { name: longLogin });
    expect(screen.getByRole("listbox")).toHaveClass(
      "w-[var(--radix-select-trigger-width)]",
      "max-w-[var(--radix-select-content-available-width)]",
    );
    expect(option.querySelector(`[title="${longLogin}"]`)).toHaveClass(
      "truncate",
    );
  });

  it("does not attach Codex CLI guidance to a generic unbound choice", async () => {
    const user = userEvent.setup();
    render(
      <CodexOAuthSection
        mode="select"
        selectedAccountId={null}
        onAccountSelect={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("combobox"));
    const option = await screen.findByRole("option", {
      name: "使用默认账号",
    });
    expect(option).not.toHaveTextContent("Codex CLI");
  });

  it("reports automatic invalidation separately from a user choice", async () => {
    const user = userEvent.setup();
    const authResult = mocks.useCodexOauth();
    const onAccountSelect = vi.fn();
    const onSelectionConfirmed = vi.fn();
    const onSelectionInvalidated = vi.fn();
    const props = {
      mode: "select" as const,
      selectedAccountId: "account-1",
      onAccountSelect,
      onSelectionConfirmed,
      onSelectionInvalidated,
    };
    const { rerender } = render(<CodexOAuthSection {...props} />);

    mocks.useCodexOauth.mockReturnValue({
      ...authResult,
      accounts: authResult.accounts.filter(
        (account: { id: string }) => account.id !== "account-1",
      ),
    });
    rerender(<CodexOAuthSection {...props} />);

    await waitFor(() => expect(onSelectionInvalidated).toHaveBeenCalledOnce());
    expect(onAccountSelect).toHaveBeenCalledWith(null);
    expect(onSelectionConfirmed).not.toHaveBeenCalled();

    rerender(<CodexOAuthSection {...props} selectedAccountId={null} />);
    await user.click(screen.getByRole("combobox"));
    await user.click(
      await screen.findByRole("option", { name: "second@example.com" }),
    );
    expect(onAccountSelect).toHaveBeenLastCalledWith("account-2");
    expect(onSelectionConfirmed).toHaveBeenCalledOnce();
  });
});
