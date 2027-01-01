import type { Provider } from "@/types";
import { resolveManagedAccountId } from "@/lib/authBinding";
import { sortProvidersForDisplay } from "@/lib/providerDisplayOrder";

/** Match the Codex page, ignoring native/unbound cards and other services. */
export function orderCodexAccounts<T extends { id: string }>(
  accounts: T[],
  providers: Record<string, Provider> | undefined,
  language: string,
): T[] {
  if (!providers || accounts.length < 2) return accounts;

  const remaining = new Map(accounts.map((account) => [account.id, account]));
  const ordered: T[] = [];
  for (const card of sortProvidersForDisplay(providers, language)) {
    const id = resolveManagedAccountId(card.meta, "codex_oauth")?.trim();
    if (!id) continue;
    const account = remaining.get(id);
    if (!account) continue;
    ordered.push(account);
    // Multiple cards can be bound to one workspace. First visible card wins.
    remaining.delete(id);
  }
  // Keep unbound accounts accessible in their existing relative order.
  return ordered.length ? [...ordered, ...remaining.values()] : accounts;
}
