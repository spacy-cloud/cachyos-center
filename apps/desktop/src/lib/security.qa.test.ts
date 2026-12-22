// QA (PR #10): findings logic, document limits and wording.
import { describe, expect, it } from 'vitest';

import { buildSecurityReport } from '../api/mockData';
import type { ListeningSocket } from '../bindings/ListeningSocket';
import type { SecurityReport } from '../bindings/SecurityReport';
import { createI18n } from '../i18n';
import { de as deDict } from '../i18n/de';
import { buildSecurityView, securityFindings, toReportDocument } from './security';

const de = createI18n('de');
const en = createI18n('en');
const NOW = 1_796_000_000;

function report(patch: Partial<SecurityReport> = {}): SecurityReport {
  return { ...buildSecurityReport(NOW, 7), ...patch };
}

const socket = (port: number, patch: Partial<ListeningSocket> = {}): ListeningSocket => ({
  protocol: 'udp',
  address: '0.0.0.0',
  port,
  exposure: 'all',
  service: null,
  process: null,
  ...patch,
});

describe('QA: findings', () => {
  it('does not claim "no failed SSH logins" when the journal does not cover the period', () => {
    const r = report({
      ssh: { ...report().ssh, active: true, failures: [] },
      journal: { access: 'full', oldestEntry: NOW - 3600, truncated: false },
    });
    const success = securityFindings(de, r).filter((f) => f.tone === 'success').map((f) => f.text);
    expect(success).not.toContain('Keine fehlgeschlagenen SSH-Anmeldungen im Zeitraum.');
  });

  it('treats the DHCPv6 client port like DHCP (discovery, not a service)', () => {
    const r = report({ listening: [socket(546, { address: 'fe80::1', exposure: 'address' })] });
    expect(securityFindings(de, r).some((f) => f.text.includes('546/UDP'))).toBe(false);
  });

  it('marks danger without firewall only for real services, not for discovery ports', () => {
    const r = report({
      firewall: [],
      listening: [socket(5353, { service: 'mDNS' }), socket(5355, { service: 'LLMNR' }), socket(68, { service: 'DHCP' })],
    });
    const fw = securityFindings(de, r).find((f) => f.text.startsWith('Keine Firewall aktiv'));
    expect(fw?.tone).toBe('warning');
  });

  it('flags PermitRootLogin yes and empty passwords as danger only while sshd runs', () => {
    const base = report().ssh;
    const settings = [
      { name: 'PermitRootLogin', value: 'YES', explicit: true },
      { name: 'PermitEmptyPasswords', value: 'yes', explicit: true },
    ];
    const on = securityFindings(de, report({ ssh: { ...base, active: true, settings } }));
    expect(on.filter((f) => f.tone === 'danger')).toHaveLength(2);
    const off = securityFindings(de, report({ ssh: { ...base, active: false, settings } }));
    expect(off.filter((f) => f.tone === 'danger')).toHaveLength(0);
  });
});

describe('QA: export document stays within the backend limits', () => {
  it('keeps every text under 2000 characters even with many reachable ports', () => {
    const listening = Array.from({ length: 300 }, (_, i) => socket(20_000 + i));
    const r = report({ listening });
    const doc = toReportDocument(de, buildSecurityView(de, r, 7), r);
    const texts = [doc.title, ...doc.meta, ...doc.blocks.flatMap((b) => (b.kind === 'heading' || b.kind === 'paragraph' ? [b.text] : b.kind === 'bullets' ? b.items : b.kind === 'callout' ? [b.title, ...b.items] : [...b.headers, ...b.rows.flat()]))];
    const longest = Math.max(...texts.map((t) => [...t].length));
    expect(longest, 'backend rejects texts over 2000 characters (MAX_TEXT)').toBeLessThanOrEqual(2000);
  });

  it('keeps the table rows under 2000 in total', () => {
    const listening = Array.from({ length: 2100 }, (_, i) => socket(1024 + i, { exposure: 'local', address: '127.0.0.1' }));
    const r = report({ listening });
    const doc = toReportDocument(de, buildSecurityView(de, r, 7), r);
    const rows = doc.blocks.reduce((n, b) => n + (b.kind === 'table' ? b.rows.length : 0), 0);
    expect(rows, 'backend rejects more than 2000 rows (MAX_ROWS)').toBeLessThanOrEqual(2000);
  });

  it('passes attacker strings through unchanged as plain text', () => {
    const evil = '[x]|`$\\input{/etc/passwd}%%<script>';
    const r = report({ ssh: { ...report().ssh, failures: [{ user: evil, address: '203.0.113.1', invalidUser: true, count: 1, last: NOW }] } });
    const doc = toReportDocument(en, buildSecurityView(en, r, 7), r);
    const cells = doc.blocks.flatMap((b) => (b.kind === 'table' ? b.rows.flat() : []));
    expect(cells).toContain(evil);
  });
});

describe('QA: wording', () => {
  it('uses a correct plural for a one-day period in the meta line', () => {
    const r = report();
    const de1 = buildSecurityView(de, r, 1).meta.join(' ');
    const en1 = buildSecurityView(en, r, 1).meta.join(' ');
    expect(de1).not.toContain('(1 Tage)');
    expect(en1).not.toContain('(1 days)');
  });

  it('uses no ASCII umlaut replacements in the new German texts', () => {
    const ascii = /(chluessel|aertung|laeuft|asswoert|ruef|ausser|eraet|aelter|zurueck|\bfuer\b|\bueber|oeffn|Ueberschrift|\bAusfuehr|ausgefuehrt|gehoer|moeglich|noetig|Gross)/;
    const entries = Object.entries(deDict).filter(([key]) => key.startsWith('security.') || key === 'nav.security');
    expect(entries.length).toBeGreaterThan(100);
    for (const [key, message] of entries) {
      for (const text of typeof message === 'string' ? [message] : [message.one, message.other]) expect(ascii.test(text), `${key}: ${text}`).toBe(false);
    }
  });
});
