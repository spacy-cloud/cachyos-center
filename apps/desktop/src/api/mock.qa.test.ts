// QA test (independent review of PR #2): the browser mock is a third copy of
// the link allowlist and must open the project link the UI shows.
import { describe, expect, it } from 'vitest';

import { DOC_URLS } from './errors';
import { createMockTransport } from './mock';

describe('browser mock open_external (QA)', () => {
  it('opens the project repository link from the About page', async () => {
    const mock = createMockTransport('', { latency: false });
    await expect(mock.invoke('open_external', { url: DOC_URLS.project })).resolves.toBeNull();
  });

  it('refuses the old repository address', async () => {
    const mock = createMockTransport('', { latency: false });
    await expect(mock.invoke('open_external', { url: 'https://github.com/Jojo252511/cachyos-center' })).rejects.toBeTruthy();
  });
});
