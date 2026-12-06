// QA round 2 (PR #10, b138dba): findings after the fixes.
import { describe, expect, it } from 'vitest';

import { buildSecurityReport } from '../api/mockData';
import type { ListeningSocket } from '../bindings/ListeningSocket';
import type { SecurityReport } from '../bindings/SecurityReport';
import { createI18n } from '../i18n';
import { buildSecurityView, securityFindings, toReportDocument } from './security';

const de = createI18n('de');
const NOW = 1_796_000_000;
const report = (patch: Partial<SecurityReport> = {}): SecurityReport => ({ ...buildSecurityReport(NOW, 7), ...patch });
const socket = (port: number, patch: Partial<ListeningSocket> = {}): ListeningSocket => ({
  protocol: 'udp',
  address: '0.0.0.0',
  port,
  exposure: 'all',
  service: null,
  process: null,
  ...patch,
});
const reachableText = (r: SecurityReport) => securityFindings(de, r).find((f) => f.text.includes('erreichbar'))?.text ?? '';

describe('QA r2: reachable services', () => {
  it('still names real UDP services on high ports (Tailscale 41641, WireGuard on a custom port)', () => {
    const r = report({ listening: [socket(41641, { process: 'tailscaled' }), socket(51871)] });
    const text = reachableText(r);
    expect(text, 'UDP services above 32768 vanish from the finding').toContain('41641');
    expect(text).toContain('51871');
  });

  it('names at most 12 services and counts the rest', () => {
    const r = report({ listening: Array.from({ length: 20 }, (_, i) => socket(1000 + i, { protocol: 'tcp' })) });
    const text = reachableText(r);
    expect(text).toContain('20 Dienste');
    expect(text).toContain('und 8 weitere');
    expect(text.length).toBeLessThan(400);
  });

  it('keeps danger without firewall when only a TCP service is reachable', () => {
    const r = report({ firewall: [], listening: [socket(22, { protocol: 'tcp', service: 'SSH' })] });
    expect(securityFindings(de, r)[0]?.tone).toBe('danger');
  });
});

describe('QA r2: journal coverage', () => {
  const base = report();
  const ssh = { ...base.ssh, active: true, failures: [] };
  const ok = (journal: SecurityReport['journal']) =>
    securityFindings(de, report({ ssh, journal })).some((f) => f.tone === 'success' && f.text.startsWith('Keine fehlgeschlagenen SSH'));
  it('claims "no failed logins" only for a full, complete, untruncated journal', () => {
    expect(ok({ access: 'full', oldestEntry: base.since - 1, truncated: false })).toBe(true);
    expect(ok({ access: 'full', oldestEntry: base.since, truncated: false })).toBe(true);
    expect(ok({ access: 'full', oldestEntry: base.since + 1, truncated: false })).toBe(false);
    expect(ok({ access: 'full', oldestEntry: base.since - 1, truncated: true })).toBe(false);
    expect(ok({ access: 'full', oldestEntry: null, truncated: false })).toBe(false);
    expect(ok({ access: 'limited', oldestEntry: base.since - 1, truncated: false })).toBe(false);
  });
});

describe('QA r2: sshd configuration', () => {
  it('downgrades the password finding and explains it when the config is incomplete', () => {
    const base = report().ssh;
    const f = securityFindings(de, report({ ssh: { ...base, active: true, configComplete: false } }));
    expect(f.find((x) => x.text.startsWith('SSH erlaubt die Anmeldung mit Passwort'))?.tone).toBe('info');
    expect(f.some((x) => x.text.startsWith('Nicht alle sshd-Konfigurationsdateien'))).toBe(true);
  });

  it('shows the hint when the main sshd_config itself is unreadable (no settings at all)', () => {
    const base = report().ssh;
    const f = securityFindings(de, report({ ssh: { ...base, active: true, configComplete: false, settings: [] } }));
    expect(f.some((x) => x.text.startsWith('Nicht alle sshd-Konfigurationsdateien'))).toBe(true);
  });
});

describe('QA r2: limits and wording', () => {
  it('keeps the export within 2000 rows even with 5000 sockets and says how many are hidden', () => {
    const listening = Array.from({ length: 5000 }, (_, i) => socket(1024 + (i % 60000), { exposure: 'local', address: '127.0.0.1', protocol: i % 2 ? 'udp' : 'tcp' }));
    const r = report({ listening });
    const view = buildSecurityView(de, r, 7);
    const doc = toReportDocument(de, view, r);
    const rows = doc.blocks.reduce((n, b) => n + (b.kind === 'table' ? b.rows.length : 0), 0);
    expect(rows).toBeLessThanOrEqual(2000);
    expect(JSON.stringify(doc)).toContain('4.700 weitere offene Ports nicht gezeigt');
  });

  it('uses "24 Stunden" in the meta line for one day', () => {
    expect(buildSecurityView(de, report(), 1).meta.join(' ')).toContain('(24 Stunden)');
    expect(buildSecurityView(de, report(), 7).meta.join(' ')).toContain('(7 Tage)');
  });
});
