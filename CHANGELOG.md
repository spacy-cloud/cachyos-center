# Changelog

Alle nennenswerten Änderungen dieses Projekts. Format angelehnt an
[Keep a Changelog](https://keepachangelog.com/de/1.1.0/), Versionierung nach
[Semantic Versioning](https://semver.org/lang/de/).

## [Unreleased]

### Hinzugefügt
- Rust-Workspace mit Kernmodell, libalpm-Bridge (per `dlopen`), Paketdienst, Systeminformationen,
  Application Core, privilegiertem D-Bus-Helper, MCP-Server und Tauri-2-Oberfläche.
- Isolierte Updateprüfung mit `checkupdates`, vollständige Upgrades in drei pacman-Phasen mit
  Plan-Prüfung vor dem Commit, Installation und konservatives Entfernen von Repository-Paketen.
- Gesundheitszentrum (`.pacnew`/`.pacsave`, Neustartempfehlung, Lock, Cache, Snapshots,
  andere Updater), Arch-/CachyOS-News, Diagnosebericht mit Bereinigung.
- Automatische Updates „Nur benachrichtigen“; „Automatisch beim nächsten Neustart installieren“
  über CachyOS `pacman-offline` (in Entwicklung, gesperrt).
- Lokaler, rein lesender MCP-Server (stdio, standardmäßig deaktiviert).
- Arch-Paketierung (PKGBUILD, Polkit-Policy, D-Bus-Aktivierung, systemd-Units), CI mit
  Secret-Scan der gesamten Git-Historie (gitleaks).
- Statusseite mit Meilensteinen, Abweichungen und nächsten Schritten (`docs/status.md`).
- Tastaturfokus bleibt erhalten, wenn ein Zustandswechsel das fokussierte Bedienelement entfernt
  oder deaktiviert (z. B. die erste Updateprüfung, „Erneut prüfen“, „Übernehmen“, der Start eines
  Upgrades im Dialog); Prüfskript `tests/ui/fokus_webkit.py` mit echten Tastendrücken in WebKitGTK.

### Geändert
- Oberfläche im Datenblatt-Look des spacy.cloud Style-Frameworks (vendort unter
  `apps/desktop/vendor/spacy/`, Herkunft und Stand in `HERKUNFT.md`): Schriften Archivo, IBM Plex
  Sans und IBM Plex Mono lokal eingebunden, eckige Bedienelemente, Linien statt Schatten, ein
  violetter Marker statt Türkis. Buttons, Felder, Tabellen, Reiter, Etiketten, Schritte und leere
  Zustände nutzen die `sc-`-Klassen des Frameworks; die eigenen Stile verwenden nur noch
  `--sc-`-Tokens. Hell und Dunkel folgen weiter `data-theme`.
- Übersicht und Systemseite: Karten einer Reihe sind gleich hoch, ihre Fußzeilen liegen auf einer
  Linie, und eine Karte allein in ihrer Reihe nimmt die ganze Breite ein. Auf der Übersicht stehen
  Updates, Software und Gesundheit nebeneinander, die Systemkarte darunter in voller Breite mit
  zweispaltigen Werten.

### Behoben
- Aktivität und Diagnosebericht nennen bei Updateprüfungen die Zahl der gefundenen Updates; der
  Bericht zeigte dort „(+0 ~0 -0)“. Der Diagnosebericht nennt außerdem die Quelle jedes Eintrags
  (App, Timer, extern) und die Anzahl bei Gesundheitshinweisen.
- Der Cache-Hinweis richtet sich nach dem, was `paccache -r` tatsächlich freigeben würde (alle
  außer den drei neuesten Versionen je Paket, Versionsvergleich wie `vercmp`), nicht mehr nach
  der Gesamtgröße. Vorher blieb er auch nach dem Aufräumen stehen.

### Sicherheit
- Abhängigkeiten mit neuen Sicherheitsmeldungen aktualisiert: tokio 1.54.1, rmcp 3.12.1,
  rustix 1.1.6, url 2.5.9, cookie 0.18.3; vite 8.3.8, eslint 10.16, typescript-eslint 8.74 und
  `npm audit fix` (keine offenen Meldungen). Das Paket verlangt `sqlite>=3.54.0`
  (RUSTSEC-2026-0459 betrifft nur die gebündelte SQLite-Quelle, die hier nicht gebaut wird).
- Jede schreibende Helper-Methode prüft den Bus-Absender per Polkit, auch das Abbrechen (eigene
  Aktion `org.cachyos-center.packages.cancel`); der Polkit-Codepfad ist gegen eine
  Test-Authority getestet.
