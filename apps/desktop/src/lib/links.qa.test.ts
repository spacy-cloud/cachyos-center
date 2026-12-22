// QA tests (independent review of PR #2): one shared case table for the
// frontend mirror and the backend (src-tauri/src/links_qa_tests.rs), so both
// must give the same answer for every case.
import { describe, expect, it } from 'vitest';

import raw from './link-cases.qa.json?raw';
import { isOpenableUrl } from './links';

interface LinkCase {
  url: string;
  expect: 'allow' | 'deny';
  note: string;
}

const cases = JSON.parse(raw) as LinkCase[];

describe('external links (QA, shared with the backend)', () => {
  it.each(cases.filter((c) => c.expect === 'allow'))('opens $note', ({ url }) => {
    expect(isOpenableUrl(url)).toBe(true);
  });

  it.each(cases.filter((c) => c.expect === 'deny'))('refuses $note', ({ url }) => {
    expect(isOpenableUrl(url)).toBe(false);
  });

  it('never accepts a URL a browser resolves outside the repository on github.com', () => {
    for (const { url } of cases) {
      if (!isOpenableUrl(url)) continue;
      const target = new URL(url);
      if (target.hostname !== 'github.com') continue;
      const path = target.pathname.toLowerCase();
      expect(path === '/spacy-cloud/cachyos-center' || path.startsWith('/spacy-cloud/cachyos-center/'), url).toBe(true);
    }
  });
});
