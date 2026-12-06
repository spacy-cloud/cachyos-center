import { CircleCheck, FileDown, FileText, FolderOpen, Info, KeyRound, Network, OctagonAlert, Shield, ShieldCheck, TriangleAlert, Users, UserCheck } from 'lucide-react';
import { useMemo, useState, type ReactNode } from 'react';

import { api } from '../api/client';
import { normalizeError } from '../api/errors';
import type { AppError } from '../bindings/AppError';
import type { ExportFormat } from '../bindings/ExportFormat';
import { Badge } from '../components/Badge';
import { Button } from '../components/Button';
import { Card } from '../components/Card';
import { ErrorPanel } from '../components/ErrorPanel';
import { ChipGroup } from '../components/Form';
import { Notice } from '../components/Notice';
import { PageHeader } from '../components/PageHeader';
import { LoadingState } from '../components/StateViews';
import { useI18n } from '../i18n';
import { SECURITY_PERIODS, buildSecurityView, toReportDocument, type Cell, type Finding, type SecurityPeriod, type SectionId, type ViewBlock } from '../lib/security';
import { useResource } from '../state/useResource';

const SECTION_ICONS: Record<SectionId, ReactNode> = {
  ssh: <KeyRound />,
  access: <UserCheck />,
  network: <Network />,
  hardening: <Shield />,
  accounts: <Users />,
};

const FINDING_ICONS: Record<Finding['tone'], ReactNode> = {
  danger: <OctagonAlert aria-hidden="true" />,
  warning: <TriangleAlert aria-hidden="true" />,
  info: <Info aria-hidden="true" />,
  success: <CircleCheck aria-hidden="true" />,
};

function CellView({ cell }: { cell: Cell }) {
  const content = cell.mono ? <code>{cell.text}</code> : cell.text;
  if (!cell.tone) return <>{content}</>;
  return <Badge tone={cell.tone}>{content}</Badge>;
}

function Block({ block }: { block: ViewBlock }) {
  switch (block.kind) {
    case 'subheading':
      return <h3 className="dialog__section-title security-subheading">{block.text}</h3>;
    case 'paragraph':
      return <p className="sc-muted security-paragraph">{block.text}</p>;
    case 'bullets':
      return (
        <ul className="security-bullets">
          {block.items.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
      );
    case 'table':
      return (
        <div className="sc-table-wrap">
          <table className="sc-table security-table">
            <caption className="sc-visually-hidden">{block.caption}</caption>
            <thead>
              <tr>
                {block.headers.map((header, index) => (
                  <th key={header} scope="col" className={block.numeric?.includes(index) ? 'sc-num' : undefined}>
                    {header}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, index) => (
                    <td key={index} className={block.numeric?.includes(index) ? 'sc-num' : undefined}>
                      <CellView cell={cell} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
}

interface ExportState {
  busy: ExportFormat | null;
  path: string | null;
  error: AppError | null;
}

export function SecurityPage() {
  const i18n = useI18n();
  const { t } = i18n;
  const [days, setDays] = useState<SecurityPeriod>(7);
  const report = useResource(`security-${days}`, () => api.getSecurityReport(days));
  const support = useResource('security-export-support', () => api.getSecurityExportSupport());
  const [exported, setExported] = useState<ExportState>({ busy: null, path: null, error: null });
  const [openError, setOpenError] = useState<AppError | null>(null);
  const openExport = async (reveal: boolean) => {
    if (!exported.path) return;
    setOpenError(null);
    try {
      await api.openSecurityExport(exported.path, reveal);
    } catch (error) {
      setOpenError(normalizeError(error));
    }
  };
  const view = useMemo(() => (report.data ? buildSecurityView(i18n, report.data, days) : null), [i18n, report.data, days]);

  const exportAs = async (format: ExportFormat) => {
    if (!view || !report.data) return;
    setExported({ busy: format, path: null, error: null });
    setOpenError(null);
    try {
      const result = await api.exportSecurityReport(toReportDocument(i18n, view, report.data), format);
      setExported({ busy: null, path: result.path, error: null });
    } catch (error) {
      setExported({ busy: null, path: null, error: normalizeError(error) });
    }
  };

  const pdfReady = Boolean(support.data?.pdfEngine);
  const pdfHint = support.data && !pdfReady ? (support.data.missingPackages.length > 0 ? t('security.export.pdfMissing', { packages: support.data.missingPackages.join(', ') }) : t('security.export.pdfNoLatex')) : null;

  return (
    <div className="page">
      <PageHeader
        title={t('security.title')}
        subtitle={t('security.subtitle')}
        actions={
          <>
            <Button icon={<FileText />} busy={exported.busy === 'markdown'} disabled={!view || exported.busy !== null} onClick={() => void exportAs('markdown')}>
              {t('security.export.markdown')}
            </Button>
            <Button
              variant="primary"
              icon={<FileDown />}
              busy={exported.busy === 'pdf'}
              disabled={!view || !pdfReady || exported.busy !== null}
              onClick={() => void exportAs('pdf')}
              title={pdfHint ?? undefined}
            >
              {t('security.export.pdf')}
            </Button>
          </>
        }
      />
      <div className="security-toolbar">
        <ChipGroup
          label={t('security.period')}
          value={String(days)}
          options={SECURITY_PERIODS.map((d) => ({ value: String(d), label: t('security.periodDays', { count: d }) }))}
          onValueChange={(value) => setDays(Number(value) as SecurityPeriod)}
        />
        {pdfHint ? <p className="sc-hint">{pdfHint}</p> : null}
      </div>
      {exported.path ? (
        <Notice
          tone="success"
          role="status"
          title={t('security.export.saved')}
          actions={
            <>
              <Button icon={<FileText />} onClick={() => void openExport(false)}>
                {t('security.export.open')}
              </Button>
              <Button icon={<FolderOpen />} onClick={() => void openExport(true)}>
                {t('security.export.reveal')}
              </Button>
            </>
          }
        >
          <code className="security-path">{exported.path}</code>
        </Notice>
      ) : null}
      {exported.error ? <ErrorPanel error={exported.error} title={t('security.export.failed')} announce /> : null}
      {openError ? <ErrorPanel error={openError} title={t('security.export.openFailed')} announce /> : null}
      {report.error ? <ErrorPanel error={report.error} onRetry={report.reload} /> : null}
      {!view && !report.error ? <LoadingState label={t('security.loading')} /> : null}
      {view ? (
        <>
          <Card title={t('security.section.summary')} icon={<ShieldCheck />}>
            <ul className="security-findings">
              {view.findings.map((finding) => (
                <li key={finding.text} className={`security-finding security-finding--${finding.tone}`}>
                  <span className="security-finding__icon">{FINDING_ICONS[finding.tone]}</span>
                  <span className="sc-visually-hidden">{t(`security.tone.${finding.tone}`)}: </span>
                  {finding.text}
                </li>
              ))}
            </ul>
            <ul className="security-bullets security-summary">
              {view.summary.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
            <p className="sc-hint">{view.meta.join(' · ')}</p>
          </Card>
          {view.sections.map((section) => (
            <Card key={section.id} id={`security-${section.id}`} title={section.title} icon={SECTION_ICONS[section.id]}>
              <div className="security-section">
                {section.blocks.map((block, index) => (
                  <Block key={index} block={block} />
                ))}
              </div>
            </Card>
          ))}
        </>
      ) : null}
    </div>
  );
}
