import { useMemo, useSyncExternalStore } from "react";

// Display-only names belong to this WebView, never to the OAuth account,
// shared settings, provider identity or synchronization payload.
const prefix = "cc-switch.authCenter.aliases.v1.";
const listeners = new Set<() => void>();
export const accountAliasLimit = 32;

export function validAccountAlias(name: string) {
  return (
    Array.from(name).length <= accountAliasLimit &&
    !/[\p{Cc}\p{Bidi_Control}\u2028\u2029]/u.test(name) &&
    (!name || /[^\s\p{Cf}]/u.test(name))
  );
}

function decode(raw: string | null) {
  const aliases = new Map<string, string>();
  if (!raw) return aliases;
  try {
    const items: unknown = JSON.parse(raw);
    if (Array.isArray(items)) {
      for (const item of items) {
        if (
          Array.isArray(item) &&
          typeof item[0] === "string" &&
          typeof item[1] === "string" &&
          item[1].trim() &&
          validAccountAlias(item[1])
        )
          aliases.set(item[0], item[1].trim());
      }
    }
  } catch {
    // An unreadable preference must not prevent account management.
  }
  return aliases;
}

function getRaw(scope: string) {
  try {
    return window.localStorage.getItem(prefix + scope);
  } catch {
    return null;
  }
}

function notify() {
  listeners.forEach((listener) => listener());
}
function onStorage(event: StorageEvent) {
  if (event.key === null || event.key.startsWith(prefix)) notify();
}
function subscribe(listener: () => void) {
  if (!listeners.size) window.addEventListener("storage", onStorage);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (!listeners.size) window.removeEventListener("storage", onStorage);
  };
}

export function useAccountAliases(scope: string): ReadonlyMap<string, string> {
  const raw = useSyncExternalStore(
    subscribe,
    () => getRaw(scope),
    () => null,
  );
  return useMemo(() => decode(raw), [raw]);
}

export function saveAccountAlias(scope: string, id: string, input: string) {
  const name = input.trim();
  if (!scope || !id || !validAccountAlias(name)) return false;
  const key = prefix + scope;
  try {
    // Re-read immediately before saving so editing one account keeps all others.
    const aliases = decode(window.localStorage.getItem(key));
    if (name) aliases.set(id, name);
    else aliases.delete(id);
    if (aliases.size)
      window.localStorage.setItem(key, JSON.stringify([...aliases]));
    else window.localStorage.removeItem(key);
  } catch {
    return false;
  }
  notify();
  return true;
}
