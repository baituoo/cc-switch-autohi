import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { AboutSection } from "@/components/settings/AboutSection";
import { DatabaseUpgrade } from "@/components/DatabaseUpgrade";
import { checkForUpdate } from "@/lib/updater";

const mocks = vi.hoisted(() => ({
  check: vi.fn(),
  invoke: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-updater", () => ({ check: mocks.check }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "4.0.65" }));
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: mocks.invoke,
}));
vi.mock("@/lib/api", () => ({
  settingsApi: { openExternal: mocks.openExternal },
  providersApi: {},
}));
vi.mock("@/contexts/UpdateContext", () => ({ useUpdate: () => ({}) }));
vi.mock("@/components/WhatsNewDialog", () => ({ WhatsNewDialog: () => null }));

const releases = "https://github.com/baituoo/cc-switch-autohi/releases";

describe("AutoHi manual updates", () => {
  it("never queries the upstream updater", async () => {
    await expect(checkForUpdate()).resolves.toEqual({ status: "manual" });
    expect(mocks.check).not.toHaveBeenCalled();
  });

  it("links to the fork even with an inherited auto-update setting", async () => {
    render(
      <AboutSection
        isPortable={false}
        autoUpdateEnabled
        onAutoSave={vi.fn()}
      />,
    );
    expect(
      await screen.findByText(/v4\.0\.65 \+ AutoHi\.1/),
    ).toBeInTheDocument();
    expect(screen.getByText("CC Switch AutoHi")).toBeInTheDocument();
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", { name: "settings.checkForUpdates" }),
    );
    expect(mocks.openExternal).toHaveBeenCalledWith(releases);
  });

  it("offers manual releases when the database is too new", () => {
    render(
      <DatabaseUpgrade payload={{ db_version: 5, supported_version: 4 }} />,
    );
    expect(mocks.invoke).not.toHaveBeenCalledWith("check_app_update_available");
    fireEvent.click(screen.getByRole("button", { name: "打开发布页" }));
    expect(mocks.invoke).toHaveBeenCalledWith("open_external", {
      url: releases,
    });
  });
});
