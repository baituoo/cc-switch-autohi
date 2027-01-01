import { describe, expect, it } from "vitest";
import type { Provider } from "@/types";
import { orderCodexAccounts } from "@/lib/codexAccountOrder";

const account = (id: string) => ({ id, login: "shared@example.com" });
const card = (
  id: string,
  accountId: string,
  extra: Partial<Provider> = {},
): Provider => ({
  id,
  name: id,
  settingsConfig: {},
  meta: {
    authBinding: {
      source: "managed_account",
      authProvider: "codex_oauth",
      accountId,
    },
  },
  ...extra,
});

describe("Codex account order", () => {
  const source = [
    account("unbound"),
    account("a"),
    account("b"),
    account("other"),
    account("c"),
  ];

  it("uses provider order with multiple cards per workspace and stable unbound accounts", () => {
    const cards = {
      later: card("later", "b", { sortIndex: 7 }),
      first: card("first", " b ", { sortIndex: 2 }),
      last: card("last", "a", { sortIndex: 6 }),
      middle: card("middle", "c", { sortIndex: 4 }),
      removed: card("removed", "gone", { sortIndex: 1 }),
    };
    expect(orderCodexAccounts(source, cards, "zh")).toEqual([
      source[2],
      source[4],
      source[1],
      source[0],
      source[3],
    ]);
    expect(source.map((a) => a.id)).toEqual([
      "unbound",
      "a",
      "b",
      "other",
      "c",
    ]);
    expect(cards.first.sortIndex).toBe(2);
  });

  it("ignores unbound cards and other services even if IDs or names match", () => {
    const cards = {
      native: card("native", "a", {
        sortIndex: 0,
        category: "official",
        meta: { providerType: "codex_oauth" },
      }),
      other: card("other", "b", {
        sortIndex: 1,
        meta: {
          authBinding: {
            source: "managed_account",
            authProvider: "github_copilot",
            accountId: "b",
          },
        },
      }),
      selected: card("selected", "c", { sortIndex: 2 }),
    };
    expect(orderCodexAccounts(source, cards, "en").map((a) => a.id)).toEqual([
      "c",
      "unbound",
      "a",
      "b",
      "other",
    ]);
  });

  it("uses creation time then localized names for cards without saved positions", () => {
    const cards = {
      z: card("Z", "a", { createdAt: 2 }),
      a: card("A", "b", { createdAt: 2 }),
      c: card("C", "c", { createdAt: 1 }),
      d: card("D", "other", { sortIndex: 5 }),
    };
    expect(orderCodexAccounts(source, cards, "en").map((a) => a.id)).toEqual([
      "other",
      "c",
      "b",
      "a",
      "unbound",
    ]);
  });

  it("preserves the original list on provider load, error, or no binding", () => {
    expect(orderCodexAccounts(source, undefined, "en")).toBe(source);
    expect(orderCodexAccounts(source, {}, "en")).toBe(source);
    expect(
      orderCodexAccounts(source, { old: card("old", "deleted") }, "en"),
    ).toBe(source);
  });
});
