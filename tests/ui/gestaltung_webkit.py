#!/usr/bin/env python3
"""QA (PR #1): design checks of the spacy.cloud framework in WebKitGTK, the engine of the app.

Uses the harness of fokus_webkit.py (private Xvfb display, real key presses, mock data) with
its own scenarios: framework fonts load, light and dark follow data-theme (light-dark()),
compact density reduces spacing, the keyboard focus of the software tabs is not cut off,
and the phases of an operation are not marked by colour alone.

Usage (from the repository root):
    dbus-run-session -- python3 tests/ui/gestaltung_webkit.py --url http://localhost:1421/
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fokus_webkit  # noqa: E402

HELPERS = r"""(() => {
  const cv = document.createElement('canvas'); cv.width = cv.height = 1;
  const cx = cv.getContext('2d', { willReadFrequently: true });
  window.__rgb = (c) => { cx.clearRect(0, 0, 1, 1); cx.fillStyle = c; cx.fillRect(0, 0, 1, 1); return [...cx.getImageData(0, 0, 1, 1).data]; };
  window.__lum = (c) => { const [r, g, b] = __rgb(c).map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  window.__theme = (t) => { document.documentElement.dataset.theme = t; return getComputedStyle(document.body).backgroundColor; };
  window.__pad = () => parseFloat(getComputedStyle(document.querySelector('.main__inner')).paddingTop);
  // Share of the focus outline that ancestors with overflow != visible cut off (0 = fully visible).
  window.__cut = (el) => {
    const s = getComputedStyle(el); if (s.outlineStyle === 'none') return 1;
    const w = parseFloat(s.outlineWidth) + parseFloat(s.outlineOffset); const r = el.getBoundingClientRect();
    const o = { l: r.left - w, t: r.top - w, r: r.right + w, b: r.bottom + w }; const v = { ...o };
    for (let e = el.parentElement; e; e = e.parentElement) {
      const c = getComputedStyle(e); const b = e.getBoundingClientRect();
      if (c.overflowX !== 'visible') { v.l = Math.max(v.l, b.left + e.clientLeft); v.r = Math.min(v.r, b.left + e.clientLeft + e.clientWidth); }
      if (c.overflowY !== 'visible') { v.t = Math.max(v.t, b.top + e.clientTop); v.b = Math.min(v.b, b.top + e.clientTop + e.clientHeight); }
    }
    const sides = [v.l > o.l + 0.5, v.t > o.t + 0.5, v.r < o.r - 0.5, v.b < o.b - 0.5].filter(Boolean).length;
    return sides / 4;
  };
  return true;
})()"""

SCENARIOS = [
    {
        "name": "Framework: Schriften aus der App geladen",
        "query": "scenario=default#/updates",
        "steps": [
            ("until", "document.getElementById('page-title')", 20),
            ("until", "document.fonts.status === 'loaded'", 10),
            ("expect", "getComputedStyle(document.body).fontFamily.includes('IBM Plex Sans')", "Grundschrift ist IBM Plex Sans"),
            ("expect", "['IBM Plex Sans', 'IBM Plex Mono', 'Archivo'].every((f) => [...document.fonts].some((x) => x.family.replace(/\"/g, '') === f && x.status === 'loaded'))",
             "Plex Sans, Plex Mono und Archivo sind geladen (lokal, keine Fehler)"),
        ],
    },
    {
        "name": "Hell und Dunkel über data-theme",
        "query": "scenario=default#/updates",
        "steps": [
            ("until", "document.getElementById('page-title')", 20),
            ("do", HELPERS),
            ("expect", "__lum(__theme('light')) > 0.7 && __lum(getComputedStyle(document.body).color) < 0.1", "hell: heller Grund, dunkle Schrift"),
            ("expect", "__lum(__theme('dark')) < 0.05 && __lum(getComputedStyle(document.body).color) > 0.6", "dunkel: dunkler Grund, helle Schrift"),
        ],
    },
    {
        "name": "Kompakte Dichte verkleinert die Abstände",
        "query": "scenario=default#/updates",
        "steps": [
            ("until", "document.getElementById('page-title')", 20),
            ("do", HELPERS),
            ("do", "(window.__p0 = (document.documentElement.dataset.density = 'comfortable', __pad())) > 0"),
            ("do", "(window.__p1 = (document.documentElement.dataset.density = 'compact', __pad())) > 0"),
            ("expect", "__p1 < __p0", "Innenabstand der Seite ist kompakt kleiner"),
            ("expect", "parseFloat(getComputedStyle(document.body).fontSize) >= 14", "Schriftgröße bleibt (mindestens 14 px)"),
        ],
    },
    {
        "name": "Software: Tastaturfokus auf dem Reiter sichtbar",
        "query": "scenario=default#/software",
        "steps": [
            ("until", "document.querySelector('[role=tab][aria-selected=true]')", 20),
            ("do", HELPERS),
            ("do", "document.getElementById('page-title').focus() ?? true"),
            ("key", ["Tab"]),
            ("wait", 0.2),
            ("expect", "document.activeElement.getAttribute('role') === 'tab'", "Tab führt auf den gewählten Reiter"),
            ("expect", "document.activeElement.matches(':focus-visible')", "Reiter zeigt :focus-visible"),
            ("expect", "__cut(document.activeElement) === 0", "Fokusrahmen des Reiters wird nicht abgeschnitten"),
        ],
    },
    {
        "name": "Vorgang: Phasen nicht nur über Farbe",
        "query": "scenario=running#/updates",
        "steps": [
            ("until", "document.querySelector('.stepper li[aria-current=step]')", 20),
            ("expect", "[...document.querySelectorAll('.stepper li.is-done')].every((li) => getComputedStyle(li, '::before').content.includes('✓'))",
             "erledigte Phasen tragen ein Häkchen"),
            ("expect", "/\\(.+\\)/.test(document.querySelector('.stepper li[aria-current=step] .sc-visually-hidden')?.textContent ?? '')",
             "aktuelle Phase hat einen Status-Text für Screenreader"),
            ("expect", "(() => { const c = document.querySelector('.stepper li[aria-current=step]'); const p = document.querySelector('.stepper .stepper__step--pending'); return !p || +getComputedStyle(c).fontWeight > +getComputedStyle(p).fontWeight; })()",
             "aktuelle Phase hebt sich auch über die Schriftstärke ab"),
        ],
    },
]

if __name__ == "__main__":
    fokus_webkit.SCENARIOS = SCENARIOS
    sys.exit(fokus_webkit.main())
