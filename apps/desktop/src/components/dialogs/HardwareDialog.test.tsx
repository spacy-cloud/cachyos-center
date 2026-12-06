import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';

import { api } from '../../api/client';
import { buildHardwareReport } from '../../api/mockData';
import { createI18n } from '../../i18n';
import { mockBackend, renderApp } from '../../test/utils';
import { HardwareDialog, hardwareText } from './HardwareDialog';

describe('HardwareDialog', () => {
  it('shows machine, processor and the device groups with translated values', async () => {
    mockBackend();
    const writeClipboard = vi.spyOn(api, 'writeClipboard').mockResolvedValue(undefined);
    renderApp(<HardwareDialog onClose={vi.fn()} />);

    const dialog = await screen.findByRole('dialog', { name: 'Hardware' });
    expect(await within(dialog).findByText('AD104 [GeForce RTX 4070]')).toBeVisible();
    expect(within(dialog).getByText('AMD Ryzen 7 7700 8-Core Processor')).toBeInTheDocument();
    expect(within(dialog).getByText('1 Sockel · 8 Kerne · 16 Threads')).toBeInTheDocument();
    expect(within(dialog).getByText('Desktop')).toBeInTheDocument();
    // Tags are translated, bytes formatted, flags shown as words.
    expect(within(dialog).getByText('Festplatte (HDD)')).toBeInTheDocument();
    expect(within(dialog).getAllByText('nein').length).toBeGreaterThan(0);
    expect(within(dialog).getByText('WLAN')).toBeInTheDocument();
    // Groups with many entries start closed.
    const pciGroup = within(dialog).getByText('Weitere PCI-Geräte').closest('details');
    expect(pciGroup).not.toHaveAttribute('open');
    expect(writeClipboard).not.toHaveBeenCalled();
  });

  it('filters across all groups and says when nothing matches', async () => {
    const user = userEvent.setup();
    mockBackend();
    renderApp(<HardwareDialog onClose={vi.fn()} />);

    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, 'iwlwifi');
    expect(screen.getByText('Wi-Fi 6E(802.11ax) AX210/AX1675* 2x2 [Typhoon Peak]')).toBeVisible();
    expect(screen.queryByText('AD104 [GeForce RTX 4070]')).not.toBeInTheDocument();
    // The overview is hidden while filtering.
    expect(screen.queryByRole('heading', { name: 'Prozessor' })).not.toBeInTheDocument();

    // A match in a group that starts closed opens it.
    await user.clear(filter);
    await user.type(filter, '1022:14d8');
    const match = screen.getByText('1022:14d8', { exact: false });
    expect(match.closest('details')).toHaveAttribute('open');

    await user.clear(filter);
    await user.type(filter, 'gibt es nicht');
    expect(screen.getByText('Kein Gerät passt zum Filter.')).toBeInTheDocument();
  });

  it('clears an active filter with the first Escape and closes with the second', async () => {
    const user = userEvent.setup();
    mockBackend();
    const onClose = vi.fn();
    renderApp(<HardwareDialog onClose={onClose} />);

    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, 'Tastatur');
    expect(screen.queryByText('AD104 [GeForce RTX 4070]')).not.toBeInTheDocument();
    await user.keyboard('{Escape}');
    expect(filter).toHaveValue('');
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('AD104 [GeForce RTX 4070]')).toBeInTheDocument();
    await user.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalled();
  });

  it('copies the plain-text listing only on an explicit click', async () => {
    const user = userEvent.setup();
    mockBackend();
    const writeClipboard = vi.spyOn(api, 'writeClipboard').mockResolvedValue(undefined);
    renderApp(<HardwareDialog onClose={vi.fn()} />);

    await screen.findByText('AD104 [GeForce RTX 4070]');
    await user.click(screen.getByRole('button', { name: 'Als Text kopieren' }));
    expect(writeClipboard).toHaveBeenCalledTimes(1);
    const text = writeClipboard.mock.calls[0]?.[0] ?? '';
    expect(text).toContain('## Grafik (2)');
    expect(text).toContain('- AD104 [GeForce RTX 4070]');
    expect(text).toContain('    Treiber: nvidia');
    expect(await screen.findByText('Hardwareliste in die Zwischenablage kopiert.')).toBeInTheDocument();
  });
});

describe('hardwareText', () => {
  it('lists every device of the report, in English as well', () => {
    const report = buildHardwareReport(0);
    const text = hardwareText(createI18n('en'), report);
    for (const device of report.devices) expect(text).toContain(`- ${device.name}`);
    expect(text).toContain('Form factor: Desktop');
    expect(text).toContain('Media: Hard disk (HDD)');
    expect(text).not.toMatch(/hardware\.(tag|detail|category)\./);
  });
});
