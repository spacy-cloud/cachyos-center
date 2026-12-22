// QA (PR #1): static checks for the switch to the spacy.cloud style framework.
// - own styles use only --sc-* / --cc-* tokens, no fixed colors
// - every used token exists (framework or app)
// - no external resources; the vendored fonts exist; CSP keeps font-src 'self'
// - the framework is loaded before the app styles
// The files are read with node:fs: Vite `?raw` imports of CSS are empty because the test
// config sets `css: false`.
import { describe, expect, it } from 'vitest';

interface Fs {
  readFileSync(path: string, encoding: 'utf8'): string;
  readdirSync(path: string): string[];
}
const fsModule = 'node:fs';
const fs = (await import(/* @vite-ignore */ fsModule)) as Fs;
// Vitest runs with apps/desktop as working directory (the config lives there).
const root = (globalThis as unknown as { process: { cwd(): string } }).process.cwd();
const read = (path: string) => fs.readFileSync(`${root}/${path}`, 'utf8');

const vendorCss = read('vendor/spacy/dist/spacy.css');
const mainSource = read('src/main.tsx');
const tauriConf = read('src-tauri/tauri.conf.json');
const ownRaw = Object.fromEntries(
  fs
    .readdirSync(`${root}/src/styles`)
    .filter((name) => name.endsWith('.css'))
    .map((name) => [`./${name}`, read(`src/styles/${name}`)]),
);
const fontFiles = fs.readdirSync(`${root}/vendor/spacy/fonts`);

const stripComments = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, '');
const own = Object.entries(ownRaw).map(([file, css]) => ({ file, css: stripComments(css) }));
const names = (css: string, pattern: RegExp) => [...css.matchAll(pattern)].map((m) => m[1] ?? '');

describe('own styles (src/styles)', () => {
  it('are all read (guards against empty files)', () => {
    expect(own.map(({ file }) => file).sort()).toEqual(['./base.css', './components.css', './layout.css', './tokens.css']);
    expect(own.every(({ css }) => css.length > 200)).toBe(true);
    expect(vendorCss.length).toBeGreaterThan(10000);
  });

  it('contain no fixed colors', () => {
    const color = /#[0-9a-f]{3,8}\b|\b(?:rgb|rgba|hsl|hsla|hwb|lab|lch|oklab|oklch)\(|:\s*(?:white|black|red|green|blue|gray|grey|orange|yellow|purple|teal|cyan|magenta|silver|navy)\b/gi;
    const hits = own.flatMap(({ file, css }) => [...css.matchAll(color)].map((m) => `${file}: ${m[0]}`));
    expect(hits).toEqual([]);
  });

  it('use only --sc-* and --cc-* custom properties', () => {
    const hits = own.flatMap(({ file, css }) => names(css, /var\(\s*(--[\w-]+)/g).filter((name) => !/^--(sc|cc)-/.test(name)).map((name) => `${file}: ${name}`));
    expect(hits).toEqual([]);
  });

  it('only use tokens that are defined', () => {
    const defined = new Set(names([vendorCss, ...own.map(({ css }) => css)].join('\n'), /(--[\w-]+)\s*:/g));
    const used = new Set(own.flatMap(({ css }) => names(css, /var\(\s*(--[\w-]+)/g)));
    expect([...used].filter((name) => !defined.has(name))).toEqual([]);
  });

  it('define only app tokens (--cc-*) or override existing framework tokens', () => {
    const vendorDefined = new Set(names(vendorCss, /(--sc-[\w-]+)\s*:/g));
    const hits = own.flatMap(({ file, css }) =>
      names(css, /(?:^|[;{\s])(--[\w-]+)\s*:/g)
        .filter((name) => !name.startsWith('--cc-') && !vendorDefined.has(name))
        .map((name) => `${file}: ${name}`),
    );
    expect(hits).toEqual([]);
  });
});

describe('vendored framework', () => {
  it('loads no external resources', () => {
    const urls = names(vendorCss, /url\(\s*['"]?([^'")]+)['"]?\s*\)/g);
    expect(urls.filter((url) => !url.startsWith('data:') && /^(?:[a-z]+:)?\/\//i.test(url))).toEqual([]);
    expect(vendorCss).not.toMatch(/@import/);
    for (const { css } of own) {
      expect(css).not.toMatch(/@import|url\(\s*['"]?(?:https?:)?\/\//i);
    }
  });

  it('has every referenced font file', () => {
    const fonts = names(vendorCss, /url\(\s*['"]?\.\.\/fonts\/([^'")]+)['"]?\s*\)/g);
    expect(fonts.length).toBeGreaterThan(0);
    const present = new Set(fontFiles);
    expect(fonts.filter((font) => !present.has(font))).toEqual([]);
  });

  it('is loaded before the app styles', () => {
    const order = ['vendor/spacy/dist/spacy.css', './styles/tokens.css', './styles/base.css', './styles/layout.css', './styles/components.css'].map((name) => mainSource.indexOf(name));
    expect(order.every((index) => index >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
  });

  it('keeps the CSP font-src self only', () => {
    const conf = JSON.parse(tauriConf) as { app: { security: { csp: string; devCsp?: string } } };
    for (const csp of [conf.app.security.csp, conf.app.security.devCsp ?? '']) {
      expect(/font-src([^;]*)/.exec(csp)?.[1]?.trim()).toBe("'self'");
    }
  });
});
