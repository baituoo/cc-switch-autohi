import { afterEach, describe, it, expect, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  saveAccountAlias,
  useAccountAliases,
  validAccountAlias,
} from "@/lib/authAccountAliases";

const prefix = "cc-switch.authCenter.aliases.v1.";
const scopes = ["chatgpt", "copilot", "workbuddy.cn", "workbuddy.global"];

afterEach(() => {
  vi.restoreAllMocks();
  for (const scope of scopes) localStorage.removeItem(prefix + scope);
});

describe("Auth Center device-local nicknames", () => {
  it("separates services, editions and workspace IDs, including object property names", () => {
    for (const scope of scopes)
      expect(saveAccountAlias(scope, "__proto__", scope)).toBe(true);
    saveAccountAlias("chatgpt", "other", "  同一邮箱  ");
    for (const scope of scopes) {
      const { result, unmount } = renderHook(() => useAccountAliases(scope));
      expect(result.current.get("__proto__")).toBe(scope);
      expect(result.current.get("other")).toBe(
        scope === "chatgpt" ? "同一邮箱" : undefined,
      );
      unmount();
    }
  });
  it("keeps the last saved name on failure and refreshes other views from storage", () => {
    const key = prefix + "chatgpt";
    const { result } = renderHook(() => useAccountAliases("chatgpt"));
    act(() => {
      saveAccountAlias("chatgpt", "a", "最初");
    });
    expect(result.current.get("a")).toBe("最初");
    const denied = vi
      .spyOn(Storage.prototype, "removeItem")
      .mockImplementation(() => {
        throw Error("disabled");
      });
    expect(saveAccountAlias("chatgpt", "a", "")).toBe(false);
    expect(result.current.get("a")).toBe("最初");
    denied.mockRestore();
    act(() => {
      localStorage.setItem(key, JSON.stringify([["a", "更新后"]]));
      window.dispatchEvent(new StorageEvent("storage", { key }));
    });
    expect(result.current.get("a")).toBe("更新后");
    act(() => {
      saveAccountAlias("chatgpt", "a", "   ");
    });
    expect(result.current.size).toBe(0);
    expect(localStorage.getItem(key)).toBeNull();
  });
  it("keeps authorization usable when storage is malformed or blocked", () => {
    localStorage.setItem(prefix + "chatgpt", "{bad");
    const { result, unmount } = renderHook(() => useAccountAliases("chatgpt"));
    expect(result.current.size).toBe(0);
    unmount();
    const blocked = vi
      .spyOn(Storage.prototype, "getItem")
      .mockImplementation(() => {
        throw Error("denied");
      });
    const other = renderHook(() => useAccountAliases("chatgpt"));
    expect(other.result.current.size).toBe(0);
    expect(saveAccountAlias("chatgpt", "a", "主用")).toBe(false);
    blocked.mockRestore();
  });
  it("limits names by Unicode characters and rejects invisible or bidirectional controls", () => {
    expect(validAccountAlias("𠮷".repeat(32))).toBe(true);
    for (const value of [
      "𠮷".repeat(33),
      "a\nb",
      "\u200B",
      "\u202Ehidden",
      "work\u2067name",
      "x\u0000y",
    ]) {
      expect(validAccountAlias(value)).toBe(false);
      expect(saveAccountAlias("chatgpt", "some", value)).toBe(false);
    }
  });
});
