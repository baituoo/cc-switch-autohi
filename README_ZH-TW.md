# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | 繁體中文 | [日本語](README_JA.md) | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Português-BR](README_BR.md) | [更新日誌](CHANGELOG.md)

**4.0.67 · AutoHi.4 · Windows x64** · [AutoHi 原始碼（autohi 分支）](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

這是以 [CC Switch v4.0.67](https://github.com/farion1231/cc-switch/blob/v4.0.67/README_ZH-TW.md) 為基礎、由 baituoo 獨立維護的非官方分支。CC Switch 原團隊與 OpenAI 均未為此分支背書。

**升級提醒**　升級前請備份共用資料目錄。4.0.67 與 4.0.66 都使用資料庫版本 32。從 8.3.0 升級時，資料庫會從版本 31 升至 32。回到 8.3.0 需要升級前的備份。需要重啟續發時，請保留 Codex 和工作階段功能。

## 功能

- 可為單一或多個帳號設定額度重設後的訊息。臨時訊息可選模型與推理強度。指定對話沿用 Codex 桌面版的設定與權限。開啟「僅傳送一次」後，確認工作啟動，從下一輪起改回在背景傳送 `hi`。
- **閒置時切換到此帳號**　兩個帳號都須參與自動切換，目前帳號須允許重新啟動。等任務與佇列處理完後，切換預設帳號並重新啟動 Codex。傳送後維持登入。
- 額度用盡時可自動切換帳號並重新啟動 Codex 桌面版。啟用對話恢復後，AutoHi 會依序嘗試接續因額度用盡而中斷的對話。預設訊息為 `继续`，可自行修改。
- 優先選五小時剩餘額度最多的帳號，同額時優先選較早重設的帳號。授權中心可查看目前直連帳號、切換目標、復原佇列與失敗原因。

## 安裝與使用

1. 請至 [AutoHi 發布頁](https://github.com/baituoo/cc-switch-autohi/releases) 手動下載或更新。若尚未提供安裝檔，請依照[建置指南](docs/AUTOHI_RELEASE.md)從原始碼建置。
2. 安裝包未經程式碼簽署。請對照 `SHA256SUMS.txt` 核對檔案，再執行 MSI 或解壓縮 ZIP 並開啟 `cc-switch.exe`。
3. 在授權中心新增 Codex 帳號，確認訊息與目標後再啟用自動化。詳見[使用指南](docs/AUTOHI.md)（簡體中文）。

## 資料與權限

AutoHi 與原版共用本機設定，免安裝版也一樣。請先備份資料，並避免同時執行兩個版本。未指定對話時，各帳號可在背景傳送訊息。指定對話時，桌面版目前的帳號必須相符。

自動傳送會消耗額度。切換帳號後，恢復對話可能會將先前的內容傳送至新帳號，並透過桌面版現有的權限與工具修改檔案。請僅使用獲授權的帳號和專案，並遵守服務條款。

## 授權與意見回饋

本專案採用 [MIT 授權條款](LICENSE)。詳見[非官方聲明與致謝](NOTICE.md)。請至 [AutoHi Issues](https://github.com/baituoo/cc-switch-autohi/issues) 回報本分支的問題，並先移除權杖、帳號資訊與私人對話。
