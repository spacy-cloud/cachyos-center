import { Copy } from 'lucide-react';
import { useId, useMemo, useState } from 'react';

import { api } from '../../api/client';
import type { CacheInfo } from '../../bindings/CacheInfo';
import type { DetailValue } from '../../bindings/DetailValue';
import type { HardwareCategory } from '../../bindings/HardwareCategory';
import type { HardwareDevice } from '../../bindings/HardwareDevice';
import type { HardwareReport } from '../../bindings/HardwareReport';
import { useI18n, type I18n } from '../../i18n';
import type { MessageKey } from '../../i18n/de';
import { useResource } from '../../state/useResource';
import { Button } from '../Button';
import { AppDialog } from '../Dialog';
import { ErrorPanel } from '../ErrorPanel';
import { KeyValue, KeyValueList } from '../KeyValue';
import { LoadingState } from '../StateViews';

/** Display order of the device groups and whether they start open. */
const CATEGORIES: { id: HardwareCategory; open: boolean }[] = [
  { id: 'gpu', open: true },
  { id: 'display', open: true },
  { id: 'storage', open: true },
  { id: 'network', open: true },
  { id: 'audio', open: true },
  { id: 'usb', open: true },
  { id: 'input', open: false },
  { id: 'power', open: true },
  { id: 'pci', open: false },
];

/** Fixed words from the backend (`DetailValue` of kind `tag`) and their labels. */
const TAGS: Record<string, MessageKey> = {
  nvme: 'hardware.tag.nvme',
  sata: 'hardware.tag.sata',
  usb: 'hardware.tag.usb',
  mmc: 'hardware.tag.mmc',
  virtio: 'hardware.tag.virtio',
  other: 'hardware.tag.other',
  ssd: 'hardware.tag.ssd',
  hdd: 'hardware.tag.hdd',
  wifi: 'hardware.tag.wifi',
  ethernet: 'hardware.tag.ethernet',
  pci: 'hardware.tag.pci',
  bluetooth: 'hardware.tag.bluetooth',
  ps2: 'hardware.tag.ps2',
  i2c: 'hardware.tag.i2c',
  host: 'hardware.tag.host',
  virtual: 'hardware.tag.virtual',
  up: 'hardware.tag.up',
  down: 'hardware.tag.down',
  dormant: 'hardware.tag.down',
  lowerlayerdown: 'hardware.tag.down',
  unknown: 'common.unknown',
  keyboard: 'hardware.tag.keyboard',
  mouse: 'hardware.tag.mouse',
  joystick: 'hardware.tag.joystick',
  charging: 'hardware.tag.charging',
  discharging: 'hardware.tag.discharging',
  full: 'hardware.tag.full',
  'not charging': 'hardware.tag.notCharging',
  device: 'hardware.tag.device',
  system: 'hardware.tag.system',
  desktop: 'hardware.chassis.desktop',
  pizzaBox: 'hardware.chassis.desktop',
  laptop: 'hardware.chassis.laptop',
  handheld: 'hardware.chassis.handheld',
  allInOne: 'hardware.chassis.allInOne',
  server: 'hardware.chassis.server',
  tablet: 'hardware.chassis.tablet',
  convertible: 'hardware.chassis.convertible',
  embedded: 'hardware.chassis.embedded',
  miniPc: 'hardware.chassis.miniPc',
};

function tagLabel(t: I18n['t'], value: string): string {
  // `inputKind` combines several words (`keyboard,mouse`).
  return value
    .split(',')
    .map((part) => (TAGS[part] ? t(TAGS[part]) : part))
    .join(', ');
}

function detailText(i18n: I18n, value: DetailValue): string {
  switch (value.kind) {
    case 'text':
      return value.value;
    case 'bytes':
      return i18n.fmt.bytes(value.value);
    case 'flag':
      return value.value ? i18n.t('common.yes') : i18n.t('common.no');
    case 'tag':
      return tagLabel(i18n.t, value.value);
  }
}

function cacheText(i18n: I18n, caches: CacheInfo[]): string {
  return caches
    .map((c) => {
      const suffix = c.kind === 'Data' ? 'd' : c.kind === 'Instruction' ? 'i' : '';
      return `L${c.level}${suffix} ${i18n.fmt.bytes(c.sizeBytes)}`;
    })
    .join(' · ');
}

const join = (...parts: (string | null | undefined)[]) => parts.filter((p): p is string => Boolean(p)).join(' ');

interface Row {
  label: string;
  value: string;
  mono?: boolean;
}

function machineRows(i18n: I18n, report: HardwareReport): Row[] {
  const { t } = i18n;
  const m = report.machine;
  const rows: Row[] = [];
  const system = join(m.systemVendor, m.systemProduct, m.systemVersion);
  if (system) rows.push({ label: t('hardware.machine.system'), value: system });
  const board = join(m.boardVendor, m.boardName, m.boardVersion);
  if (board) rows.push({ label: t('hardware.machine.board'), value: board });
  const firmware = join(m.firmwareVendor, m.firmwareVersion, m.firmwareDate ? `(${m.firmwareDate})` : null);
  if (firmware) rows.push({ label: t('hardware.machine.firmware'), value: firmware });
  if (m.chassis) rows.push({ label: t('hardware.machine.chassis'), value: tagLabel(t, m.chassis) });
  return rows;
}

function cpuRows(i18n: I18n, report: HardwareReport): Row[] {
  const { t } = i18n;
  const c = report.cpu;
  const rows: Row[] = [{ label: t('hardware.cpu.model'), value: c.model }];
  if (c.vendor) rows.push({ label: t('hardware.cpu.vendor'), value: c.vendor });
  if (c.family !== null) {
    rows.push({ label: t('hardware.cpu.signature'), value: [c.family, c.modelNumber, c.stepping].map((v) => v ?? '?').join(' / '), mono: true });
  }
  if (c.microcode) rows.push({ label: t('hardware.cpu.microcode'), value: c.microcode, mono: true });
  rows.push({ label: t('hardware.cpu.topology'), value: t('hardware.cpu.topologyValue', { sockets: c.sockets, cores: c.cores, threads: c.threads }) });
  if (c.maxMhz !== null) {
    rows.push({
      label: t('hardware.cpu.clock'),
      value: c.minMhz !== null ? t('hardware.cpu.clockRange', { min: c.minMhz, max: c.maxMhz }) : t('hardware.cpu.clockMax', { max: c.maxMhz }),
    });
  }
  if (c.caches.length > 0) rows.push({ label: t('hardware.cpu.caches'), value: cacheText(i18n, c.caches) });
  if (c.isaLevel) rows.push({ label: t('hardware.cpu.isa'), value: c.isaLevel });
  rows.push({ label: t('hardware.cpu.virtualization'), value: c.virtualization ?? t('hardware.cpu.virtualizationOff') });
  return rows;
}

function memoryRows(i18n: I18n, report: HardwareReport): Row[] {
  const { t, fmt } = i18n;
  return [
    { label: t('hardware.memory.total'), value: fmt.bytes(report.memory.totalBytes) },
    { label: t('hardware.memory.swap'), value: report.memory.swapTotalBytes > 0 ? fmt.bytes(report.memory.swapTotalBytes) : t('common.none') },
  ];
}

function deviceRows(i18n: I18n, device: HardwareDevice): Row[] {
  const { t } = i18n;
  const rows: Row[] = [];
  if (device.vendor) rows.push({ label: t('hardware.field.vendor'), value: device.vendor });
  if (device.driver) rows.push({ label: t('hardware.field.driver'), value: device.driver, mono: true });
  for (const d of device.details) rows.push({ label: t(`hardware.detail.${d.key}`), value: detailText(i18n, d.value) });
  if (device.ids) rows.push({ label: t('hardware.field.ids'), value: device.ids, mono: true });
  if (device.location) rows.push({ label: t('hardware.field.location'), value: device.location, mono: true });
  return rows;
}

/** Every word of the filter occurs in what the user sees (translated values) or the raw data. */
function matches(i18n: I18n, device: HardwareDevice, needle: string): boolean {
  if (!needle) return true;
  const haystack = [
    device.name,
    device.vendor,
    device.driver,
    device.ids,
    device.location,
    ...device.details.map((d) => String(d.value.value)),
    ...deviceRows(i18n, device).map((row) => row.value),
  ]
    .filter(Boolean)
    .join('\n')
    .toLowerCase();
  return needle
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((word) => haystack.includes(word));
}

/** Plain text of the whole report (for the clipboard), in the UI language. */
export function hardwareText(i18n: I18n, report: HardwareReport): string {
  const { t } = i18n;
  const lines: string[] = [t('hardware.title'), ''];
  const block = (title: string, rows: Row[]) => {
    lines.push(`## ${title}`);
    for (const row of rows) lines.push(`${row.label}: ${row.value}`);
    lines.push('');
  };
  block(t('hardware.section.machine'), machineRows(i18n, report));
  block(t('hardware.section.cpu'), cpuRows(i18n, report));
  block(t('hardware.section.memory'), memoryRows(i18n, report));
  for (const { id } of CATEGORIES) {
    const devices = report.devices.filter((d) => d.category === id);
    if (devices.length === 0) continue;
    lines.push(`## ${t(`hardware.category.${id}`)} (${devices.length})`);
    for (const device of devices) {
      lines.push(`- ${device.name}`);
      for (const row of deviceRows(i18n, device)) lines.push(`    ${row.label}: ${row.value}`);
    }
    lines.push('');
  }
  return lines.join('\n').trimEnd() + '\n';
}

function Rows({ rows }: { rows: Row[] }) {
  return (
    <KeyValueList className="kv--compact">
      {rows.map((row, index) => (
        <KeyValue key={`${index}-${row.label}`} label={row.label}>
          {row.mono ? <code>{row.value}</code> : row.value}
        </KeyValue>
      ))}
    </KeyValueList>
  );
}

function ReportView({ report, filter }: { report: HardwareReport; filter: string }) {
  const i18n = useI18n();
  const { t } = i18n;
  const groups = CATEGORIES.map((c) => ({ ...c, devices: report.devices.filter((d) => d.category === c.id && matches(i18n, d, filter)) })).filter(
    (g) => g.devices.length > 0,
  );
  return (
    <div className="hw-report">
      {filter ? null : (
        <div className="hw-overview">
          <section className="hw-block" aria-labelledby="hw-machine">
            <h3 id="hw-machine" className="dialog__section-title">
              {t('hardware.section.machine')}
            </h3>
            <Rows rows={machineRows(i18n, report)} />
          </section>
          <section className="hw-block" aria-labelledby="hw-cpu">
            <h3 id="hw-cpu" className="dialog__section-title">
              {t('hardware.section.cpu')}
            </h3>
            <Rows rows={cpuRows(i18n, report)} />
          </section>
          <section className="hw-block" aria-labelledby="hw-memory">
            <h3 id="hw-memory" className="dialog__section-title">
              {t('hardware.section.memory')}
            </h3>
            <Rows rows={memoryRows(i18n, report)} />
            <p className="sc-hint">{t('hardware.memory.modulesHint')}</p>
          </section>
        </div>
      )}
      {groups.length === 0 ? <p className="sc-muted">{t('hardware.noMatch')}</p> : null}
      {groups.map((group) => (
        // A filter opens every group that still has matches.
        <details key={`${group.id}-${filter ? 'f' : 'n'}`} className="details sc-details hw-group" open={filter ? true : group.open}>
          <summary>
            <span className="hw-group__label">
              {t(`hardware.category.${group.id}`)}{' '}
              <span className="sc-count">
                <span aria-hidden="true">{group.devices.length}</span>
                <span className="sc-visually-hidden">{t('hardware.deviceCount', { count: group.devices.length })}</span>
              </span>
            </span>
          </summary>
          <ul className="hw-devices">
            {group.devices.map((device, index) => (
              <li key={`${device.ids ?? ''}-${device.location ?? ''}-${index}`} className="hw-device">
                <p className="hw-device__name">{device.name}</p>
                <Rows rows={deviceRows(i18n, device)} />
              </li>
            ))}
          </ul>
        </details>
      ))}
    </div>
  );
}

/** In-app dialog with everything the system reports about its hardware. */
export function HardwareDialog({ onClose }: { onClose(): void }) {
  const i18n = useI18n();
  const { t } = i18n;
  const filterId = useId();
  const report = useResource('hardware-report', () => api.getHardwareReport());
  const [filter, setFilter] = useState('');
  const [copyState, setCopyState] = useState<'idle' | 'busy' | 'done' | 'failed'>('idle');
  const text = useMemo(() => (report.data ? hardwareText(i18n, report.data) : null), [i18n, report.data]);

  const copy = async () => {
    if (text === null) return;
    setCopyState('busy');
    try {
      await api.writeClipboard(text);
      setCopyState('done');
    } catch {
      setCopyState('failed');
    }
  };

  return (
    <AppDialog
      open
      variant="wide"
      // The first Escape clears an active filter, the next one closes the dialog.
      onEscapeKeyDown={(event) => {
        if (filter) {
          event.preventDefault();
          setFilter('');
        }
      }}
      onOpenChange={(open) => (open ? undefined : onClose())}
      title={t('hardware.title')}
      description={t('hardware.description')}
      footer={
        <>
          <span className="dialog__status" role="status">
            {copyState === 'done' ? t('hardware.copied') : copyState === 'failed' ? t('common.copyFailed') : ''}
          </span>
          <Button onClick={onClose}>{t('common.close')}</Button>
          <Button variant="primary" icon={<Copy />} busy={copyState === 'busy'} disabled={text === null} onClick={() => void copy()}>
            {t('hardware.copy')}
          </Button>
        </>
      }
    >
      {report.error ? <ErrorPanel error={report.error} onRetry={report.reload} /> : null}
      {!report.data && !report.error ? <LoadingState label={t('hardware.loading')} /> : null}
      {report.data ? (
        <>
          <div className="field sc-field hw-filter">
            <label className="sc-field-label" htmlFor={filterId}>
              {t('hardware.filter')}
            </label>
            <input
              id={filterId}
              className="sc-input"
              type="search"
              value={filter}
              placeholder={t('hardware.filterPlaceholder')}
              onChange={(event) => setFilter(event.target.value)}
            />
          </div>
          <ReportView report={report.data} filter={filter.trim()} />
        </>
      ) : null}
    </AppDialog>
  );
}
