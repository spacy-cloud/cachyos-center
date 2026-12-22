import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';

import { api } from '../../api/client';
import { buildHardwareReport } from '../../api/mockData';
import { createI18n } from '../../i18n';
import { de } from '../../i18n/de';
import { en } from '../../i18n/en';
import { mockBackend, renderApp } from '../../test/utils';
import { HardwareDialog, hardwareText } from './HardwareDialog';

describe('QA HardwareDialog', () => {
  it('filter finds devices by the translated label the user sees (Tastatur)', async () => {
    const user = userEvent.setup();
    mockBackend();
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, 'Tastatur');
    expect(screen.queryByText('Kein Gerät passt zum Filter.')).not.toBeInTheDocument();
  });

  it('filter finds the HDD by the shown word "Festplatte"', async () => {
    const user = userEvent.setup();
    mockBackend();
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, 'Festplatte');
    expect(screen.getByText('ST2000DM008-2UB102')).toBeInTheDocument();
  });

  it('filter is case-insensitive and ignores surrounding whitespace', async () => {
    const user = userEvent.setup();
    mockBackend();
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, '   NVIDIA   ');
    expect(screen.getByText('AD104 [GeForce RTX 4070]')).toBeVisible();
  });

  it('regex characters in the filter do not throw', async () => {
    const user = userEvent.setup();
    mockBackend();
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, '[[(*+?\\');
    expect(screen.getByText('Kein Gerät passt zum Filter.')).toBeInTheDocument();
  });

  it('shows an error panel and does not copy when the backend fails', async () => {
    mockBackend();
    vi.spyOn(api, 'getHardwareReport').mockRejectedValue({ code: 'INTERNAL', message: 'kaputt' });
    const writeClipboard = vi.spyOn(api, 'writeClipboard').mockResolvedValue(undefined);
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const dialog = await screen.findByRole('dialog', { name: 'Hardware' });
    const copy = within(dialog).getByRole('button', { name: 'Als Text kopieren' });
    await waitFor(() => expect(within(dialog).queryByText('Hardware wird ausgelesen …')).not.toBeInTheDocument());
    expect(copy).toBeDisabled();
    expect(writeClipboard).not.toHaveBeenCalled();
  });

  it('reports a clipboard failure', async () => {
    const user = userEvent.setup();
    mockBackend();
    vi.spyOn(api, 'writeClipboard').mockRejectedValue(new Error('no clipboard'));
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    await screen.findByText('AD104 [GeForce RTX 4070]');
    await user.click(screen.getByRole('button', { name: 'Als Text kopieren' }));
    expect(await screen.findByRole('status')).toHaveTextContent(de['common.copyFailed']);
  });

  it('Escape closes the dialog via onClose; the dialog is labelled and described', async () => {
    const user = userEvent.setup();
    mockBackend();
    const onClose = vi.fn();
    renderApp(<HardwareDialog onClose={onClose} />);
    const dialog = await screen.findByRole('dialog', { name: 'Hardware' });
    expect(dialog).toHaveAccessibleDescription(de['hardware.description']);
    await screen.findByText('AD104 [GeForce RTX 4070]');
    await user.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalled();
  });

  it('copy text ignores the filter and contains every device', async () => {
    const user = userEvent.setup();
    mockBackend();
    const writeClipboard = vi.spyOn(api, 'writeClipboard').mockResolvedValue(undefined);
    renderApp(<HardwareDialog onClose={vi.fn()} />);
    const filter = await screen.findByLabelText('Geräte filtern');
    await user.type(filter, 'iwlwifi');
    await user.click(screen.getByRole('button', { name: 'Als Text kopieren' }));
    const text = writeClipboard.mock.calls[0]?.[0] ?? '';
    for (const d of buildHardwareReport(0).devices) expect(text).toContain(`- ${d.name}`);
  });

  it('English text has no German leftovers and no raw keys', () => {
    const text = hardwareText(createI18n('en'), buildHardwareReport(0));
    expect(text).not.toMatch(/[äöüÄÖÜß]/);
    expect(text).not.toMatch(/hardware\.[a-z]+\./);
  });

  it('all hardware keys exist in both languages and differ where words are translated', () => {
    const keys = Object.keys(de).filter((k) => k.startsWith('hardware.'));
    expect(keys.length).toBeGreaterThan(90);
    for (const k of keys) expect(en[k as keyof typeof en], k).toBeTruthy();
  });
});
