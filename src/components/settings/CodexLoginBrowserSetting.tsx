import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useAuthOpenBrowser } from "@/lib/authLoginLink";
import { SettingsRow } from "@/components/settings/SettingsLayout";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  codexLoginBrowsers,
  loginBrowserNames,
  readLoginBrowser,
  writeLoginBrowser,
  type BrowserInventory,
  type BrowserPreference,
} from "@/lib/codexLoginBrowser";

export function CodexLoginBrowserSetting() {
  const { t } = useTranslation();
  const openBrowser = useAuthOpenBrowser();
  const [selected, setSelected] = useState(readLoginBrowser);
  const [inventory, setInventory] = useState<BrowserInventory | null>(null);

  useEffect(() => {
    let cancelled = false;
    void codexLoginBrowsers().then(
      (result) => {
        if (!cancelled) setInventory(result);
      },
      () => {
        if (!cancelled) setInventory({ automatic: null, available: [] });
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  const title = t("codexOauth.privateBrowser.title");
  const automatic = inventory?.automatic;
  const missing =
    selected !== "auto" && !inventory?.available.includes(selected);
  const unavailable = inventory && (missing || !inventory.available.length);

  return (
    <SettingsRow
      label={title}
      description={
        !openBrowser ? (
          t("codexOauth.privateBrowser.copyOnly", {
            setting: t("authCenter.openBrowser.title"),
          })
        ) : unavailable ? (
          <span className="text-warning-text">
            {t("codexOauth.privateBrowser.unavailable")}
          </span>
        ) : (
          t("codexOauth.privateBrowser.description")
        )
      }
      help={{ title, body: t("codexOauth.privateBrowser.help") }}
      control={
        <Select
          value={selected}
          onValueChange={(value: BrowserPreference) => {
            setSelected(value);
            writeLoginBrowser(value);
          }}
        >
          <SelectTrigger aria-label={title} className="h-8 w-[176px]">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            <SelectItem value="auto">
              {t("codexOauth.privateBrowser.auto")}
              {automatic &&
                " · " +
                  loginBrowserNames[automatic].replace(
                    /^(Microsoft|Google) /,
                    "",
                  )}
            </SelectItem>
            {missing && (
              <SelectItem value={selected} disabled>
                {loginBrowserNames[selected]}
              </SelectItem>
            )}
            {inventory?.available.map((browser) => (
              <SelectItem key={browser} value={browser}>
                {loginBrowserNames[browser]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  );
}
