import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";

type Step = {
  id?: string;
  if?: string;
  run?: string;
  uses?: string;
  with?: Record<string, unknown>;
};
const read = (file: string) =>
  readFileSync(path.resolve(__dirname, "../..", file), "utf8");
const autoHiRelease = JSON.parse(read("autohi-release.json"));
const release = parse(read(".github/workflows/release.yml"));
const steps = release.jobs.package.steps as Step[];
const cache = steps.find((step) => step.id === "release-cache")!;
const build = steps.find((step) => step.run?.includes("package-autohi.ps1"))!;

describe("AutoHi Windows packaging", () => {
  it("uses a pinned release-only dependency cache after selecting Rust", () => {
    const rust = steps.find((step) => step.run?.includes("rustc --version"))!;
    expect(rust).toBeDefined();
    expect(cache.uses).toMatch(/^Swatinem\/rust-cache@[0-9a-f]{40}$/);
    expect(steps.indexOf(cache)).toBeGreaterThan(steps.indexOf(rust));
    expect(steps.indexOf(build)).toBeGreaterThan(steps.indexOf(cache));
    expect(cache.with).toMatchObject({
      workspaces: "src-tauri -> target",
      "shared-key": expect.stringMatching(
        /^autohi-windows-2022-x64-release-v\d+$/,
      ),
      "cache-targets": true,
      "cache-bin": false,
      "cache-workspace-crates": false,
      "cache-on-failure": false,
      "save-if": "${{ github.ref == 'refs/heads/autohi' }}",
    });
    expect(cache.with).not.toHaveProperty("cache-directories");
    expect(cache.with).not.toHaveProperty("key");
  });

  it("always builds locked sources and only uploads the versioned package folder", () => {
    expect(build.if).toBeUndefined();
    expect(build.run).toBe("./scripts/package-autohi.ps1");
    expect(read("scripts/package-autohi.ps1")).toContain("'--locked'");
    const upload = steps.find((step) =>
      step.uses?.startsWith("actions/upload-artifact@"),
    )!;
    expect(steps.indexOf(upload)).toBeGreaterThan(steps.indexOf(build));
    expect(upload.with?.path).toBe(
      "release/${{ steps.version.outputs.version }}/",
    );
    expect(Object.keys(release.on)).toEqual(["workflow_dispatch"]);
    expect(release.on.workflow_dispatch.inputs.draft.default).toBe(false);
    expect(release.jobs.draft.if).toContain("inputs.draft &&");
    expect(release.jobs.draft.if).toContain(
      "github.event.repository.default_branch",
    );
    expect(release.permissions).toEqual({ contents: "read" });
    expect(release.jobs.package.permissions).toBeUndefined();
  });

  it("preserves the independent installer and keeps version metadata in sync", () => {
    const config = JSON.parse(read("src-tauri/tauri.conf.json"));
    const version = JSON.parse(read("package.json")).version;
    expect(version).toBe("4.0.67");
    expect(config.version).toBe(version);
    expect(read("src-tauri/Cargo.toml").match(/^version = "(.+)"/m)?.[1]).toBe(
      version,
    );
    expect(read("src-tauri/Cargo.lock")).toMatch(
      new RegExp(
        'name = "cc-switch"\\r?\\nversion = "' +
          version.replaceAll(".", "\\.") +
          '"',
      ),
    );
    expect(config.identifier).toBe("io.github.baituoo.cc-switch-autohi");
    expect(config.bundle.createUpdaterArtifacts).toBe(false);
    expect(config.bundle.windows.allowDowngrades).toBe(true);
    expect(config.bundle.windows.wix).toMatchObject({
      upgradeCode: "8480d651-fef5-4e30-80fe-9a465e160c8a",
      template: "wix/per-user-main.wxs",
    });
    expect(config.plugins.updater).toBeUndefined();
    expect(JSON.parse(read(`src/whats-new/${version}.json`)).version).toBe(
      version,
    );
    expect(autoHiRelease).toMatchObject({
      baseVersion: version,
      revision: 1,
      label: "AutoHi.1",
      releaseVersion: "4.0.67-ah1",
      tag: "autohi-v4.0.67-ah1",
    });
    expect(read("scripts/package-autohi.ps1")).toContain(
      "CC-Switch-AutoHi-$releaseVersion-windows-x64",
    );
  });
});
