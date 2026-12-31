import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

// 各语言的说明都需要区分上游版本、AutoHi 的下载渠道和随附许可。
const ROOT = path.resolve(__dirname, "../..");

const READMES = [
  ["README.md", "English"],
  ["README_ZH.md", "简体中文"],
  ["README_ZH-TW.md", "繁體中文"],
  ["README_JA.md", "日本語"],
  ["README_KO.md", "한국어"],
  ["README_TR.md", "Türkçe"],
  ["README_RU.md", "Русский"],
  ["README_DE.md", "Deutsch"],
  ["README_BR.md", "Português-BR"],
] as const;

const read = (file: string) => readFileSync(path.join(ROOT, file), "utf8");

const headingLevels = (text: string) =>
  [...text.matchAll(/^(#{1,4}) /gm)].map((m) => m[1].length);

const english = read("README.md");
const version = JSON.parse(read("package.json")).version;

describe.each(READMES)("%s", (file) => {
  it("exists", () => {
    expect(existsSync(path.join(ROOT, file))).toBe(true);
  });

  const text = existsSync(path.join(ROOT, file)) ? read(file) : "";

  it("links every other README from its language switcher", () => {
    const switcher = text
      .split("\n")
      .find(
        (line) => line.includes("(CHANGELOG.md)") && line.includes("README"),
      );
    expect(switcher, "language switcher line").toBeDefined();
    for (const [other, name] of READMES) {
      if (other === file) {
        expect(switcher).toContain(name);
        expect(switcher).not.toContain(`(${other})`);
      } else {
        expect(switcher).toContain(`[${name}](${other})`);
      }
    }
  });

  it("keeps the same heading structure as the English README", () => {
    expect(headingLevels(text)).toEqual(headingLevels(english));
  });

  it("credits upstream and links to the fork's own release channel", () => {
    expect(text).toMatch(/^# CC Switch AutoHi\s/);
    expect(text).toContain(version);
    expect(text).toContain("https://github.com/farion1231/cc-switch/");
    expect(text).toContain(
      "(https://github.com/baituoo/cc-switch-autohi/releases)",
    );
    expect(text).not.toContain(
      "https://github.com/farion1231/cc-switch/releases",
    );
  });

  it("links to the included license, notice and AutoHi guides", () => {
    for (const target of [
      "LICENSE",
      "NOTICE.md",
      "docs/AUTOHI.md",
      "docs/AUTOHI_RELEASE.md",
    ]) {
      expect(text).toContain(`(${target})`);
      expect(existsSync(path.join(ROOT, target))).toBe(true);
    }
  });
});
