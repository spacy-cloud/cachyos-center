/**
 * Security overview: findings and a structured view of the report.
 *
 * The page and the export (Markdown, PDF) are built from the same
 * `SecurityView`, so a saved report shows exactly what the page shows.
 */
import type { ReportBlock } from '../bindings/ReportBlock';
import type { ReportDocument } from '../bindings/ReportDocument';
import type { SecurityReport } from '../bindings/SecurityReport';
import type { I18n } from '../i18n';
import type { MessageKey } from '../i18n/de';

export const SECURITY_PERIODS = [1, 7, 30] as const;
export type SecurityPeriod = (typeof SECURITY_PERIODS)[number];

export type FindingTone = 'danger' | 'warning' | 'info' | 'success';

export interface Finding {
  tone: FindingTone;
  text: string;
}

export type CellTone = 'success' | 'warning' | 'danger' | 'neutral';

export interface Cell {
  text: string;
  tone?: CellTone;
  mono?: boolean;
}

export type ViewBlock =
  | { kind: 'subheading'; text: string }
  | { kind: 'paragraph'; text: string }
  | { kind: 'bullets'; items: string[] }
  | { kind: 'table'; caption: string; headers: string[]; rows: Cell[][]; numeric?: number[] };

export type SectionId = 'ssh' | 'access' | 'network' | 'hardening' | 'accounts';

export interface ViewSection {
  id: SectionId;
  title: string;
  blocks: ViewBlock[];
}

export interface SecurityView {
  title: string;
  meta: string[];
  findings: Finding[];
  /** Key figures of the period (like the summary of the server reports). */
  summary: string[];
  sections: ViewSection[];
}

const sum = (values: number[]) => values.reduce((a, b) => a + b, 0);
const setting = (report: SecurityReport, name: string) => report.ssh.settings.find((s) => s.name === name)?.value.toLowerCase();

/** Ports that only answer service discovery in the LAN and are no remote access. */
const DISCOVERY = new Set(['mDNS', 'LLMNR', 'SSDP', 'DHCP', 'DHCPv6']);
/** Start of the kernel's ephemeral port range. */
const EPHEMERAL = 32768;
/** Programs whose unnamed high UDP sockets are client connections (WebRTC, QUIC), not services. */
const UDP_CLIENTS = new Set(['firefox', 'floorp', 'librewolf', 'zen', 'chromium', 'chrome', 'brave', 'vivaldi-bin', 'thunderbird', 'steamwebhelper', 'Discord', 'electron']);
/** Most rows shown in a table; the backend accepts at most 2000 in total. */
const MAX_TABLE_ROWS = 300;
/** Most services named in one finding. */
const MAX_NAMED = 12;

function reachable(report: SecurityReport) {
  return report.listening.filter((s) => s.exposure !== 'local');
}

/** Distinct `port/protocol` of reachable services, without discovery protocols. */
function reachableServices(report: SecurityReport): string[] {
  const seen = new Set<string>();
  for (const s of reachable(report)) {
    if (s.service && DISCOVERY.has(s.service)) continue;
    if (s.protocol === 'udp' && (s.port === 546 || s.port === 547)) continue;
    if (s.protocol === 'udp' && !s.service && s.port >= EPHEMERAL && s.process && UDP_CLIENTS.has(s.process)) continue;
    seen.add(`${s.port}/${s.protocol.toUpperCase()}${s.service ? ` (${s.service})` : ''}`);
  }
  return [...seen];
}

export function securityFindings(i18n: I18n, report: SecurityReport): Finding[] {
  const { t, fmt } = i18n;
  const out: Finding[] = [];
  const add = (tone: FindingTone, key: MessageKey, params?: Record<string, string | number>) => out.push({ tone, text: t(key, params) });

  if (report.journal.access === 'limited') add('warning', 'security.finding.journalLimited');
  if (report.journal.access === 'unavailable') add('warning', 'security.finding.journalUnavailable');
  if (report.journal.oldestEntry !== null && report.journal.oldestEntry > report.since) {
    add('info', 'security.finding.journalShort', { date: fmt.dateTime(report.journal.oldestEntry) });
  }
  if (report.journal.truncated) add('info', 'security.finding.journalTruncated');

  const firewallActive = report.firewall.filter((f) => f.active).map((f) => f.name);
  const services = reachableServices(report);
  if (firewallActive.length === 0) {
    add(services.length > 0 ? 'danger' : 'warning', 'security.finding.noFirewall');
  }

  const ssh = report.ssh;
  if (ssh.active) {
    if (setting(report, 'PermitRootLogin') === 'yes') add('danger', 'security.finding.sshRootPassword');
    if (setting(report, 'PermitEmptyPasswords') === 'yes') add('danger', 'security.finding.sshEmptyPasswords');
    if (setting(report, 'PasswordAuthentication') === 'yes') add(ssh.configComplete ? 'warning' : 'info', 'security.finding.sshPassword');
  }
  const failures = sum(ssh.failures.map((f) => f.count));
  if (failures > 0) {
    const addresses = new Set(ssh.failures.map((f) => f.address)).size;
    add('warning', 'security.finding.sshFailures', { count: failures, addresses });
  }
  const refused = sum(report.sudo.map((s) => s.refused));
  if (refused > 0) add('warning', 'security.finding.sudoRefused', { count: refused });
  const authFailures = sum(report.authFailures.map((a) => a.count));
  if (authFailures > 0) add('info', 'security.finding.authFailures', { count: authFailures });

  const vulnerable = report.hardening.vulnerabilities.filter((v) => v.vulnerable);
  if (vulnerable.length > 0) add('warning', 'security.finding.cpuVulnerable', { names: fmt.list(vulnerable.map((v) => v.name)) });
  if (report.hardening.unencryptedSwap.length > 0 && report.hardening.encryption.some((m) => m.encrypted === true)) {
    add('warning', 'security.finding.swapUnencrypted');
  }
  if (report.pendingUpdates !== null && report.pendingUpdates > 0) add('info', 'security.finding.updates', { count: report.pendingUpdates });

  if (services.length > 0) {
    const named = services.slice(0, MAX_NAMED);
    const rest = services.length - named.length;
    const list = rest > 0 ? `${named.join(', ')} ${t('common.more', { count: rest })}` : fmt.list(named);
    add('info', 'security.finding.reachable', { count: services.length, services: list });
  }
  if (report.hardening.secureBoot === 'setupMode') add('warning', 'security.finding.secureBootSetup');
  if (report.hardening.secureBoot === 'disabled') add('info', 'security.finding.secureBootOff');
  if (report.hardening.encryption.some((m) => m.encrypted === false)) add('info', 'security.finding.notEncrypted');
  const kernel = report.hardening.kernel.filter((k) => !k.ok);
  if (kernel.length > 0) add('info', 'security.finding.kernel', { names: fmt.list(kernel.map((k) => k.name)) });

  if (firewallActive.length > 0) add('success', 'security.finding.firewall', { names: fmt.list(firewallActive) });
  // Only when the journal covers the whole period; otherwise silence proves nothing.
  const journalComplete =
    report.journal.access === 'full' && !report.journal.truncated && report.journal.oldestEntry !== null && report.journal.oldestEntry <= report.since;
  if (ssh.active && failures === 0 && journalComplete) add('success', 'security.finding.noSshFailures');
  if (ssh.active && !ssh.configComplete) add('info', 'security.finding.sshConfigIncomplete');
  if (report.hardening.secureBoot === 'enabled') add('success', 'security.finding.secureBootOn');

  const order: Record<FindingTone, number> = { danger: 0, warning: 1, info: 2, success: 3 };
  return out.sort((a, b) => order[a.tone] - order[b.tone]);
}

function table(caption: string, headers: string[], rows: Cell[][], numeric?: number[]): ViewBlock {
  return { kind: 'table', caption, headers, rows, numeric };
}

const text = (value: string | number): Cell => ({ text: String(value) });
const mono = (value: string | number): Cell => ({ text: String(value), mono: true });

export function buildSecurityView(i18n: I18n, report: SecurityReport, days: SecurityPeriod): SecurityView {
  const { t, fmt } = i18n;
  const none = (key: MessageKey): ViewBlock => ({ kind: 'paragraph', text: t(key) });
  const yes = t('common.yes');
  const no = t('common.no');
  const status = (ok: boolean | null, okText: string, badText: string, badTone: CellTone = 'warning'): Cell =>
    ok === null ? { text: t('common.unknown'), tone: 'neutral' } : ok ? { text: okText, tone: 'success' } : { text: badText, tone: badTone };

  const ssh = report.ssh;
  const failures = sum(ssh.failures.map((f) => f.count));
  const logins = sum(ssh.logins.map((l) => l.count));
  const sudoCommands = sum(report.sudo.map((s) => s.commands));
  const refused = sum(report.sudo.map((s) => s.refused));
  const firewallActive = report.firewall.filter((f) => f.active).map((f) => f.name);
  const services = reachableServices(report);

  // ---- SSH
  const sshBlocks: ViewBlock[] = [];
  sshBlocks.push({
    kind: 'paragraph',
    text: !ssh.installed
      ? t('security.ssh.notInstalled')
      : ssh.active
        ? t('security.ssh.running', { enabled: ssh.enabled ? t('security.ssh.enabled') : t('security.ssh.notEnabled') })
        : t('security.ssh.stopped', { enabled: ssh.enabled ? t('security.ssh.enabled') : t('security.ssh.notEnabled') }),
  });
  if (ssh.settings.length > 0) {
    sshBlocks.push({ kind: 'subheading', text: t('security.ssh.settings') });
    sshBlocks.push(
      table(
        t('security.ssh.settings'),
        [t('security.col.option'), t('security.col.value'), t('security.col.source')],
        ssh.settings.map((s) => {
          const risky =
            (s.name === 'PasswordAuthentication' && s.value === 'yes') ||
            (s.name === 'PermitRootLogin' && s.value === 'yes') ||
            (s.name === 'PermitEmptyPasswords' && s.value === 'yes');
          return [mono(s.name), { text: s.value, mono: true, tone: risky ? 'warning' : undefined }, text(s.explicit ? t('security.ssh.explicit') : t('security.ssh.default'))];
        }),
      ),
    );
  }
  if (ssh.installed) {
    sshBlocks.push({
      kind: 'paragraph',
      text:
        ssh.authorizedKeys.length > 0
          ? t('security.ssh.keys', { count: ssh.authorizedKeys.length, types: fmt.list([...new Set(ssh.authorizedKeys)]) })
          : t('security.ssh.noKeys'),
    });
  }
  sshBlocks.push({ kind: 'subheading', text: t('security.ssh.logins') });
  sshBlocks.push(
    ssh.logins.length > 0
      ? table(
          t('security.ssh.logins'),
          [t('security.col.user'), t('security.col.method'), t('security.col.address'), t('security.col.count'), t('security.col.last')],
          ssh.logins.map((l) => [text(l.user), text(l.method), mono(l.address), text(fmt.number(l.count)), text(fmt.dateTime(l.last))]),
          [3],
        )
      : none('security.none'),
  );
  sshBlocks.push({ kind: 'subheading', text: t('security.ssh.failures') });
  sshBlocks.push(
    ssh.failures.length > 0
      ? table(
          t('security.ssh.failures'),
          [t('security.col.triedUser'), t('security.col.address'), t('security.col.userExists'), t('security.col.count'), t('security.col.last')],
          ssh.failures.map((f) => [mono(f.user), mono(f.address), text(f.invalidUser ? no : yes), text(fmt.number(f.count)), text(fmt.dateTime(f.last))]),
          [3],
        )
      : none('security.none'),
  );

  // ---- Privileges and logins
  const access: ViewBlock[] = [{ kind: 'subheading', text: t('security.access.sudo') }];
  access.push(
    report.sudo.length > 0
      ? table(
          t('security.access.sudo'),
          [t('security.col.user'), t('security.col.commands'), t('security.col.refused'), t('security.col.last')],
          report.sudo.map((s) => [
            text(s.user),
            text(fmt.number(s.commands)),
            { text: fmt.number(s.refused), tone: s.refused > 0 ? 'warning' : undefined },
            text(fmt.dateTime(s.last)),
          ]),
          [1, 2],
        )
      : none('security.none'),
  );
  access.push({ kind: 'subheading', text: t('security.access.failures') });
  access.push(
    report.authFailures.length > 0
      ? table(
          t('security.access.failures'),
          [t('security.col.service'), t('security.col.user'), t('security.col.count'), t('security.col.last')],
          report.authFailures.map((a) => [mono(a.service), text(a.user || '–'), text(fmt.number(a.count)), text(fmt.dateTime(a.last))]),
          [2],
        )
      : none('security.none'),
  );
  access.push({ kind: 'subheading', text: t('security.access.sessions') });
  access.push(
    report.sessions.length > 0
      ? table(
          t('security.access.sessions'),
          [t('security.col.user'), t('security.col.count'), t('security.col.last')],
          report.sessions.map((s) => [text(s.user), text(fmt.number(s.count)), text(fmt.dateTime(s.last))]),
          [1],
        )
      : none('security.none'),
  );

  // ---- Network
  const network: ViewBlock[] = [{ kind: 'subheading', text: t('security.network.firewall') }];
  network.push(
    report.firewall.length > 0
      ? table(
          t('security.network.firewall'),
          [t('security.col.service'), t('security.col.enabled'), t('security.col.active')],
          report.firewall.map((f) => [mono(f.name), text(f.enabled ? yes : no), { text: f.active ? yes : no, tone: f.active ? 'success' : 'neutral' }]),
        )
      : none('security.network.noFirewall'),
  );
  network.push({ kind: 'paragraph', text: t('security.network.rulesHint') });
  network.push({ kind: 'subheading', text: t('security.network.listening') });
  const shown = report.listening.slice(0, MAX_TABLE_ROWS);
  network.push(
    shown.length > 0
      ? table(
          t('security.network.listening'),
          [t('security.col.protocol'), t('security.col.address'), t('security.col.port'), t('security.col.service'), t('security.col.process'), t('security.col.reachable')],
          shown.map((s) => [
            text(s.protocol.toUpperCase()),
            mono(s.address),
            mono(s.port),
            text(s.service ?? '–'),
            s.process ? mono(s.process) : text('–'),
            { text: t(`security.exposure.${s.exposure}`), tone: s.exposure === 'all' ? 'warning' : s.exposure === 'address' ? 'neutral' : 'success' },
          ]),
          [2],
        )
      : none('security.none'),
  );
  if (report.listening.length > shown.length) {
    network.push({ kind: 'paragraph', text: t('security.network.more', { count: report.listening.length - shown.length }) });
  }
  network.push({ kind: 'paragraph', text: t('security.network.processHint') });

  // ---- Hardening
  const h = report.hardening;
  const secureBoot: Cell =
    h.secureBoot === 'enabled'
      ? { text: t('security.secureBoot.enabled'), tone: 'success' }
      : h.secureBoot === 'setupMode'
        ? { text: t('security.secureBoot.setupMode'), tone: 'warning' }
        : h.secureBoot === 'disabled'
          ? { text: t('security.secureBoot.disabled'), tone: 'warning' }
          : { text: t(`security.secureBoot.${h.secureBoot}`), tone: 'neutral' };
  const vulnerable = h.vulnerabilities.filter((v) => v.vulnerable);
  const checks: Cell[][] = [[text(t('security.hardening.secureBoot')), secureBoot]];
  for (const m of h.encryption) {
    checks.push([text(t('security.hardening.encryption', { mount: m.mount })), status(m.encrypted, t('security.hardening.encrypted'), t('security.hardening.notEncrypted'), 'neutral')]);
  }
  checks.push([
    text(t('security.hardening.swap')),
    h.unencryptedSwap.length > 0 ? { text: t('security.hardening.swapPlain', { files: fmt.list(h.unencryptedSwap) }), tone: 'warning' } : { text: t('security.hardening.swapOk'), tone: 'success' },
  ]);
  checks.push([
    text(t('security.hardening.cpu')),
    vulnerable.length > 0
      ? { text: t('security.hardening.cpuVulnerable', { count: vulnerable.length, total: h.vulnerabilities.length }), tone: 'warning' }
      : { text: t('security.hardening.cpuOk', { total: h.vulnerabilities.length }), tone: 'success' },
  ]);
  checks.push([text(t('security.hardening.lsm')), mono(h.lsm.length > 0 ? h.lsm.join(', ') : '–')]);
  const hardening: ViewBlock[] = [table(t('security.section.hardening'), [t('security.col.check'), t('security.col.result')], checks)];
  if (vulnerable.length > 0) {
    hardening.push({ kind: 'subheading', text: t('security.hardening.vulnerable') });
    hardening.push(table(t('security.hardening.vulnerable'), [t('security.col.name'), t('security.col.status')], vulnerable.map((v) => [mono(v.name), { text: v.status, tone: 'warning' }])));
  }
  if (h.kernel.length > 0) {
    hardening.push({ kind: 'subheading', text: t('security.hardening.kernel') });
    hardening.push(
      table(
        t('security.hardening.kernel'),
        [t('security.col.setting'), t('security.col.value'), t('security.col.recommended'), t('security.col.result')],
        h.kernel.map((k) => [mono(k.name), mono(k.value), mono(k.recommended), { text: k.ok ? t('checkState.ok') : t('checkState.warning'), tone: k.ok ? 'success' : 'warning' }]),
      ),
    );
  }

  // ---- Accounts
  const accounts: ViewBlock[] = [
    report.accounts.length > 0
      ? table(
          t('security.section.accounts'),
          [t('security.col.user'), t('security.col.uid'), t('security.col.shell'), t('security.col.admin')],
          report.accounts.map((a) => [text(a.name), mono(a.uid), mono(a.shell), { text: a.admin ? yes : no, tone: a.admin ? 'warning' : undefined }]),
          [1],
        )
      : none('security.none'),
    { kind: 'paragraph', text: t('security.accounts.hint') },
  ];

  const summary = [
    t('security.summary.ssh', { logins, failures }),
    t('security.summary.sudo', { commands: sudoCommands, refused }),
    firewallActive.length > 0 ? t('security.summary.firewallOn', { names: fmt.list(firewallActive) }) : t('security.summary.firewallOff'),
    t('security.summary.reachable', { count: services.length }),
    t('security.summary.hardening', {
      secureBoot: secureBoot.text,
      encryption: h.encryption.length === 0 ? t('common.unknown') : h.encryption.every((m) => m.encrypted === true) ? t('security.hardening.encrypted') : t('security.hardening.notEncrypted'),
    }),
  ];

  return {
    title: t('security.reportTitle'),
    meta: [
      ...(report.host ? [t('security.meta.host', { host: report.host })] : []),
      t('security.meta.period', { from: fmt.dateTime(report.since), to: fmt.dateTime(report.until), period: t('security.periodDays', { count: days }) }),
      t('security.meta.created', { date: fmt.dateTime(report.collectedAt) }),
    ],
    findings: securityFindings(i18n, report),
    summary,
    sections: [
      { id: 'ssh', title: t('security.section.ssh'), blocks: sshBlocks },
      { id: 'access', title: t('security.section.access'), blocks: access },
      { id: 'network', title: t('security.section.network'), blocks: network },
      { id: 'hardening', title: t('security.section.hardening'), blocks: hardening },
      { id: 'accounts', title: t('security.section.accounts'), blocks: accounts },
    ],
  };
}

/** Plain document for the backend renderers (Markdown, LaTeX). */
export function toReportDocument(i18n: I18n, view: SecurityView, report: SecurityReport): ReportDocument {
  const { t } = i18n;
  const blocks: ReportBlock[] = [{ kind: 'heading', level: 1, text: t('security.section.summary') }, { kind: 'bullets', items: view.summary }];
  const alarming = view.findings.filter((f) => f.tone === 'danger' || f.tone === 'warning').map((f) => f.text);
  const hints = view.findings.filter((f) => f.tone === 'info').map((f) => f.text);
  const good = view.findings.filter((f) => f.tone === 'success').map((f) => f.text);
  blocks.push(
    alarming.length > 0
      ? { kind: 'callout', tone: 'warning', title: t('security.findings.alarming'), items: alarming }
      : { kind: 'callout', tone: 'success', title: t('security.findings.nothing'), items: [] },
  );
  if (hints.length > 0) blocks.push({ kind: 'callout', tone: 'info', title: t('security.findings.hints'), items: hints });
  if (good.length > 0) blocks.push({ kind: 'callout', tone: 'success', title: t('security.findings.good'), items: good });
  for (const section of view.sections) {
    blocks.push({ kind: 'heading', level: 1, text: section.title });
    for (const block of section.blocks) {
      switch (block.kind) {
        case 'subheading':
          blocks.push({ kind: 'heading', level: 2, text: block.text });
          break;
        case 'paragraph':
          blocks.push({ kind: 'paragraph', text: block.text });
          break;
        case 'bullets':
          blocks.push({ kind: 'bullets', items: block.items });
          break;
        case 'table':
          blocks.push({ kind: 'table', headers: block.headers, rows: block.rows.map((row) => row.map((cell) => cell.text)) });
          break;
      }
    }
  }
  const date = new Date(report.collectedAt * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  const stamp = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}-${pad(date.getHours())}${pad(date.getMinutes())}`;
  return {
    title: view.title,
    meta: [...view.meta, t('security.meta.generator')],
    blocks,
    fileStem: `${t('security.fileStem')}-${stamp}`,
  };
}
