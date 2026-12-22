# Herkunft

Kopie des spacy.cloud Style-Frameworks (Projekt `spacycloud/devops/style-framework`, derzeit
nicht öffentlich),
Version 0.1.0, Stand Branch `staging`, Commit `4b2c999a` (2026-11-03).

Übernommen sind nur `dist/spacy.css` und `fonts/`, beides unverändert. Die Oberfläche
importiert `dist/spacy.css` in `src/main.tsx`; Vite kopiert die Schriften beim Bauen mit, die
App lädt also nichts aus dem Netz (passt zur CSP `font-src 'self'`).

Aktualisieren: beide Ordner aus dem Framework neu kopieren, Commit und Datum hier anpassen,
Oberfläche hell und dunkel ansehen. Eigene Anpassungen gehören nicht hierher, sondern nach
`src/styles/`.

Lizenzen:

- Schriften (Archivo, IBM Plex Sans, IBM Plex Mono): SIL Open Font License 1.1, siehe
  [fonts/OFL.md](fonts/OFL.md).
- CSS: GNU GPL v3 oder später (`GPL-3.0-or-later`), wie cachyos-center selbst (siehe
  [LICENSE](../../../../LICENSE)); `dist/spacy.css` trägt ab der nächsten Framework-Version auch
  die SPDX-Kennung.
