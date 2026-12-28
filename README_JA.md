# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | 日本語 | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Changelog](CHANGELOG.md)

**8.3.0 · Windows x64** · [AutoHi のソースコード（autohi ブランチ）](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

[CC Switch v4.0.59](https://github.com/farion1231/cc-switch/blob/v4.0.59/README_JA.md) をベースに、baituoo が独自に保守する非公式フォークです。CC Switch の開発チームおよび OpenAI の公認は受けていません。

## 機能

- 利用枠のリセット後に送るメッセージ（例 `hi`）をアカウントごとに設定できます。複数アカウントへの一括設定や、モデル、推論の強度、Codex デスクトップ版の会話の選択にも対応しています。
- 利用上限に達すると、アカウントを自動で切り替えて Codex デスクトップ版を再起動できます。会話の再開を有効にすると、上限に達して中断した会話を順番に再開します。再開時のメッセージは既定の `继续` から変更できます。

## インストールと使い方

1. インストールや更新には [AutoHi のリリースページ](https://github.com/baituoo/cc-switch-autohi/releases) から手動でダウンロードしてください。配布ファイルがまだない場合は、[ビルド手順](docs/AUTOHI_RELEASE.md)に従ってソースからビルドできます。
2. 配布ファイルにはコード署名がありません。`SHA256SUMS.txt` と照合してから、MSI を実行するか、ZIP を展開して `cc-switch.exe` を起動してください。
3. 認証センターで Codex アカウントを追加し、送信内容と宛先を確認してから自動化を有効にします。詳しくは[利用ガイド](docs/AUTOHI.md)（簡体字中国語）をご覧ください。

## データと権限

ポータブル版も含め、AutoHi は元の CC Switch とローカル設定を共有します。事前にバックアップを取り、両方を同時に起動しないでください。会話を指定しなければ各アカウントからバックグラウンドで送信できます。会話を指定した場合は、デスクトップ版で使用中のアカウントと送信元が一致する必要があります。

自動送信は利用枠を消費します。切り替え後に会話を再開すると、それまでの会話内容が新しいアカウントに送信されたり、デスクトップ版の権限とツールでファイルが変更されたりすることがあります。利用を許可されたアカウントとプロジェクトに限り、サービスの利用規約に従ってください。

## ライセンスとフィードバック

[MIT ライセンス](LICENSE)を適用しています。[非公式フォークに関する説明と謝辞](NOTICE.md)もご確認ください。このフォークの不具合は、トークン、アカウント情報、非公開の会話を取り除いてから [AutoHi Issues](https://github.com/baituoo/cc-switch-autohi/issues) にご報告ください。
