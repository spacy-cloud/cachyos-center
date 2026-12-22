import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';

import { api } from '../api/client';
import { buildSecurityReport } from '../api/mockData';
import type { ReportDocument } from '../bindings/ReportDocument';
import type { SecurityReport } from '../bindings/SecurityReport';
import { createI18n } from '../i18n';
import { buildSecurityView, securityFindings, toReportDocument } from '../lib/security';
import { mockBackend, renderApp } from '../test/utils';
import { SecurityPage } from './SecurityPage';

const de = createI18n('de');
const en = createI18n('en');

function report(patch: Partial<SecurityReport> = {}): SecurityReport {
  return { ...buildSecurityReport(1_796_000_000, 7), ...patch };
}

describe('securityFindings', () => {
  it('flags password SSH, failed logins and unmitigated CPU bugs, sorted by severity', () => {
    const findings = securityFindings(de, report());
    const texts = findings.map((f) => f.text);
    expect(texts).toContain('SSH erlaubt die Anmeldung mit Passwort. Mit Schlüsseln und PasswordAuthentication no sind Passwort-Angriffe ausgeschlossen.');
    expect(texts.some((t) => t.startsWith('24 fehlgeschlagene SSH-Anmeldungen von 3 Adresse(n)'))).toBe(true);
    expect(texts.some((t) => t.includes('gather_data_sampling'))).toBe(true);
    expect(texts).toContain('Firewall aktiv: ufw.');
    const order = findings.map((f) => f.tone);
    expect(order).toEqual([...order].sort((a, b) => ['danger', 'warning', 'info', 'success'].indexOf(a) - ['danger', 'warning', 'info', 'success'].indexOf(b)));
  });

  it('is critical when services are reachable and no firewall runs', () => {
    const r = report({ firewall: [{ name: 'ufw', enabled: false, active: false }] });
    const first = securityFindings(de, r)[0];
    expect(first?.tone).toBe('danger');
    expect(first?.text).toContain('Keine Firewall aktiv');
  });

  it('ignores discovery protocols when counting reachable services', () => {
    const r = report({
      listening: [{ protocol: 'udp', address: '0.0.0.0', port: 5353, exposure: 'all', service: 'mDNS', process: null }],
    });
    expect(securityFindings(de, r).some((f) => f.text.includes('erreichbar'))).toBe(false);
  });

  it('warns when the journal is limited or shorter than the period', () => {
    const r = report({ journal: { access: 'limited', oldestEntry: 1_796_000_000 - 2 * 86_400, truncated: true } });
    const texts = securityFindings(de, r).map((f) => f.text);
    expect(texts.some((t) => t.startsWith('Das Systemjournal ist nur eingeschränkt lesbar'))).toBe(true);
    expect(texts.some((t) => t.startsWith('Das Journal reicht nur bis'))).toBe(true);
    expect(texts.some((t) => t.includes('50.000'))).toBe(true);
  });
});

describe('toReportDocument', () => {
  it('contains every section, the findings as callouts and plain-text tables', () => {
    const r = report();
    const view = buildSecurityView(de, r, 7);
    const doc = toReportDocument(de, view, r);
    expect(doc.title).toBe('Sicherheitsbericht');
    expect(doc.fileStem).toMatch(/^Sicherheitsbericht-\d{4}-\d{2}-\d{2}-\d{4}$/);
    const headings = doc.blocks.filter((b) => b.kind === 'heading' && b.level === 1).map((b) => (b.kind === 'heading' ? b.text : ''));
    expect(headings).toEqual(['Kurzfassung', 'SSH', 'Rechte und Anmeldungen', 'Netzwerk', 'Systemhärtung', 'Konten']);
    const callout = doc.blocks.find((b) => b.kind === 'callout' && b.tone === 'warning');
    expect(callout && callout.kind === 'callout' ? callout.title : '').toBe('Auffällig');
    for (const block of doc.blocks) {
      if (block.kind === 'table') for (const row of block.rows) expect(row).toHaveLength(block.headers.length);
    }
    expect(JSON.stringify(doc)).not.toMatch(/security\.[a-z]+\./);
  });

  it('is complete in English and uses a valid file name', () => {
    const r = report();
    const doc = toReportDocument(en, buildSecurityView(en, r, 7), r);
    expect(doc.title).toBe('Security report');
    expect(doc.fileStem).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(JSON.stringify(doc)).not.toMatch(/[äöüß]|security\.[a-z]+\./);
  });
});

describe('SecurityPage', () => {
  it('shows summary and sections and reloads for another period', async () => {
    const user = userEvent.setup();
    mockBackend();
    const getReport = vi.spyOn(api, 'getSecurityReport');
    renderApp(<SecurityPage />);

    expect(await screen.findByRole('heading', { name: 'Kurzfassung' })).toBeInTheDocument();
    for (const name of ['SSH', 'Rechte und Anmeldungen', 'Netzwerk', 'Systemhärtung', 'Konten']) {
      expect(screen.getByRole('heading', { name })).toBeInTheDocument();
    }
    expect(screen.getByRole('table', { name: 'Offene Ports' })).toBeInTheDocument();
    expect(getReport).toHaveBeenLastCalledWith(7);

    await user.click(screen.getByRole('radio', { name: '30 Tage' }));
    expect(getReport).toHaveBeenLastCalledWith(30);
  });

  it('exports Markdown only on click and offers to open the file', async () => {
    const user = userEvent.setup();
    mockBackend();
    const exportReport = vi.spyOn(api, 'exportSecurityReport');
    const open = vi.spyOn(api, 'openSecurityExport').mockResolvedValue(undefined);
    renderApp(<SecurityPage />);

    await screen.findByRole('heading', { name: 'Kurzfassung' });
    expect(exportReport).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Als Markdown speichern' }));
    expect(exportReport).toHaveBeenCalledTimes(1);
    const [doc, format] = exportReport.mock.calls[0] as [ReportDocument, string];
    expect(format).toBe('markdown');
    expect(doc.blocks.length).toBeGreaterThan(10);

    const status = await screen.findByRole('status');
    expect(within(status).getByText(/Sicherheitsbericht-.*\.md$/)).toBeInTheDocument();
    await user.click(within(status).getByRole('button', { name: 'Im Ordner zeigen' }));
    expect(open).toHaveBeenCalledWith(expect.stringMatching(/\.md$/), true);
  });

  it('disables the PDF export and explains why without LaTeX', async () => {
    mockBackend();
    vi.spyOn(api, 'getSecurityExportSupport').mockResolvedValue({ pdfEngine: null, missingPackages: [], directory: '/tmp' });
    renderApp(<SecurityPage />);

    await screen.findByRole('heading', { name: 'Kurzfassung' });
    expect(await screen.findByText(/Für den PDF-Export wird LaTeX gebraucht/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Als PDF speichern' })).toBeDisabled();
  });
});
