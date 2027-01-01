# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | Deutsch | [Português-BR](README_BR.md) | [Changelog](CHANGELOG.md)

**4.0.67 · AutoHi.1 · Windows x64** · [AutoHi-Quellcode im Branch autohi](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

AutoHi ist ein inoffizieller Fork von [CC Switch v4.0.67](https://github.com/farion1231/cc-switch/blob/v4.0.67/README_DE.md). baituoo pflegt ihn unabhängig vom ursprünglichen Projekt. Weder das CC-Switch-Team noch OpenAI haben diesen Fork offiziell anerkannt.

**Vor dem Update**  Sichern Sie den gemeinsamen Datenordner. Wie 4.0.66 verwendet 4.0.67 die Datenbankversion 32. Das Update von 8.3.0 hebt die Version von 31 auf 32 an. Für eine Rückkehr zu 8.3.0 brauchen Sie die alte Sicherung. Lassen Sie Codex und Sitzungen für die Wiederaufnahme aktiviert.

## Funktionen

- Richten Sie Nachrichten nach der Kontingentzurücksetzung für ein oder mehrere Konten ein. Für temporäre Nachrichten können Sie Modell und Denkaufwand wählen. Ausgewählte Chats verwenden die Einstellungen und Berechtigungen von Codex Desktop. Mit „Nur einmal senden“ wird nach dem Start der Aufgabe bei künftigen Zurücksetzungen wieder `hi` im Hintergrund gesendet.
- **Bei Leerlauf zu diesem Konto wechseln**　Beide Konten müssen am Kontowechsel teilnehmen. Das aktuelle Konto muss Neustarts erlauben. Nach Abschluss aller Aufgaben und Nachrichten wechselt AutoHi das Standardkonto, startet Codex neu und bleibt angemeldet.
- Wenn das Kontingent erschöpft ist, kann AutoHi das Konto wechseln und die Codex-Desktop-App neu starten. Bei aktivierter Wiederaufnahme setzt die App Chats, die wegen des Nutzungslimits unterbrochen wurden, nacheinander fort. Die voreingestellte Nachricht `继续` lässt sich ändern.
- Bevorzugt wird das größte verbleibende 5-Stunden-Kontingent, bei Gleichstand der frühere Reset. Das Autorisierungszentrum zeigt das aktuelle Direktkonto, das Ziel, die Warteschlange und Fehlerursachen.

## Installation und Verwendung

1. Laden Sie Installationspakete und Updates manuell von der [AutoHi-Releaseseite](https://github.com/baituoo/cc-switch-autohi/releases) herunter. Falls dort noch keine Pakete verfügbar sind, können Sie die Anwendung nach der [Build-Anleitung](docs/AUTOHI_RELEASE.md) aus dem Quellcode erstellen.
2. Die Pakete sind nicht digital signiert. Vergleichen Sie die SHA-256-Prüfsumme des Downloads mit dem Eintrag in `SHA256SUMS.txt`. Führen Sie anschließend die MSI-Datei aus oder entpacken Sie das ZIP-Archiv und starten Sie `cc-switch.exe`.
3. Fügen Sie Ihre Codex-Konten im Autorisierungszentrum hinzu. Prüfen Sie Nachricht und Ziel, bevor Sie die Automatisierung aktivieren. Weitere Hinweise finden Sie im [Benutzerhandbuch](docs/AUTOHI.md) (auf vereinfachtem Chinesisch).

## Daten und Berechtigungen

AutoHi und das ursprüngliche CC Switch nutzen dieselben lokalen Einstellungen. Das gilt auch für die portable Version. Sichern Sie Ihre Einstellungen vorab und vermeiden Sie den gleichzeitigen Betrieb beider Anwendungen. Ohne ausgewählten Chat kann jedes Konto im Hintergrund Nachrichten senden. Für einen bestimmten Chat muss das sendende Konto mit dem aktiven Konto der Desktop-App übereinstimmen.

Automatische Nachrichten verbrauchen Kontingent. Wenn Sie einen Chat nach einem Kontowechsel fortsetzen, können bisherige Gesprächsinhalte an das neue Konto übermittelt werden. Die Werkzeuge der Desktop-App können im Rahmen ihrer Berechtigungen Dateien ändern. Verwenden Sie ausschließlich Konten und Projekte, für die Sie autorisiert sind, und beachten Sie die Nutzungsbedingungen des Dienstes.

## Lizenz und Feedback

Es gilt die [MIT-Lizenz](LICENSE). Beachten Sie die [Hinweise zum inoffiziellen Fork und die Danksagung](NOTICE.md). Melden Sie Fehler in diesem Fork unter [AutoHi Issues](https://github.com/baituoo/cc-switch-autohi/issues). Entfernen Sie vorher alle Zugangstoken, Kontodaten und privaten Gesprächsinhalte.
