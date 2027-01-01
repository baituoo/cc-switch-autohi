import type { Provider } from "@/types";
import { getLocaleFromLanguage } from "@/components/usage/format";

/**
 * 供应商卡片的显示顺序：有 sortIndex 的按它排在前面，其余按创建时间、再按名称。
 * 列表、复制供应商和授权中心共用这一份规则。
 */
export function sortProvidersForDisplay(
  providers: Record<string, Provider>,
  language: string,
): Provider[] {
  const locale = getLocaleFromLanguage(language);
  return Object.values(providers).sort((a, b) => {
    if (a.sortIndex !== undefined && b.sortIndex !== undefined) {
      return a.sortIndex - b.sortIndex;
    }
    if (a.sortIndex !== undefined) return -1;
    if (b.sortIndex !== undefined) return 1;

    const timeA = a.createdAt ?? 0;
    const timeB = b.createdAt ?? 0;
    if (timeA && timeB && timeA !== timeB) {
      return timeA - timeB;
    }

    return a.name.localeCompare(b.name, locale);
  });
}
