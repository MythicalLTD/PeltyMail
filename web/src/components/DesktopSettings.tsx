import { useState } from 'react';
import { Button, PasswordInput, Select, Stack, Switch, Text } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { autostartLabel, getDesktop, lockNow, saveDesktop, setPin, type DesktopPrefs, type DesktopSettings as Settings } from '../lib/desktop';
import { Group as RowGroup, ListRow, Sheet } from './ui';

const MIN_PIN = 6;

/** Sets, changes or removes the PIN. The app opens its window again on `page`. */
export function PinForm({ mode, page, onDone }: { mode: 'set' | 'change' | 'remove'; page: string; onDone: () => void }) {
  const [current, setCurrent] = useState('');
  const [pin, setNewPin] = useState('');
  const [again, setAgain] = useState('');
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (mode !== 'remove' && pin.length < MIN_PIN) return setError(`Use at least ${MIN_PIN} characters`);
    if (mode !== 'remove' && pin !== again) return setError('The two PINs are not the same');
    setError('');
    setSaving(true);
    try {
      await setPin({ current: mode === 'set' ? undefined : current, pin: mode === 'remove' ? undefined : pin, page });
      notifications.show({ message: mode === 'remove' ? 'PIN removed' : 'PIN saved' });
      onDone();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <form onSubmit={submit}>
      <Stack>
        {mode !== 'set' && (
          <PasswordInput label="Current PIN" size="md" value={current} onChange={(e) => setCurrent(e.currentTarget.value)} autoComplete="off" data-autofocus />
        )}
        {mode !== 'remove' && (
          <>
            <PasswordInput
              label="New PIN"
              description={`At least ${MIN_PIN} characters. Letters work too and make it stronger.`}
              size="md"
              value={pin}
              onChange={(e) => setNewPin(e.currentTarget.value)}
              autoComplete="off"
              data-autofocus={mode === 'set' || undefined}
            />
            <PasswordInput label="Repeat it" size="md" value={again} onChange={(e) => setAgain(e.currentTarget.value)} autoComplete="off" />
            <Text fz={13} c="dimmed">
              If you forget it, nobody can recover it. You would have to erase the data on this computer and connect your accounts again.
            </Text>
          </>
        )}
        {error && (
          <Text fz={14} c="red" role="alert">
            {error}
          </Text>
        )}
        <Button type="submit" size="lg" fullWidth loading={saving}>
          {mode === 'remove' ? 'Remove PIN' : 'Save PIN'}
        </Button>
      </Stack>
    </form>
  );
}

export function DesktopSettings() {
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ['desktop'], queryFn: getDesktop });
  const [form, setForm] = useState<'set' | 'change' | 'remove' | null>(null);

  const save = async (change: { autostart?: boolean; prefs?: Partial<DesktopPrefs> }) => {
    try {
      qc.setQueryData<Settings>(['desktop'], await saveDesktop(change));
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };
  if (!data) return null;
  const { prefs } = data;

  const row = (key: Exclude<keyof DesktopPrefs, 'lock_after'>, title: string, subtitle: string) => (
    <ListRow
      title={title}
      subtitle={subtitle}
      chevron={false}
      right={<Switch checked={prefs[key]} onChange={(e) => save({ prefs: { [key]: e.currentTarget.checked } })} aria-label={title} />}
    />
  );

  return (
    <>
      <RowGroup title="PIN" footer="Everything stored on this computer is encrypted. With a PIN, it only opens after you type it. Mail keeps arriving while PeltyMail is locked.">
        {data.pin ? (
          <>
            <ListRow
              title="Lock when not used"
              chevron={false}
              right={
                <Select
                  w={150}
                  aria-label="Lock when not used"
                  allowDeselect={false}
                  value={String(prefs.lock_after)}
                  onChange={(v) => save({ prefs: { lock_after: Number(v) } })}
                  data={[
                    { value: '0', label: 'Never' },
                    { value: '5', label: 'After 5 minutes' },
                    { value: '15', label: 'After 15 minutes' },
                    { value: '60', label: 'After an hour' },
                  ]}
                />
              }
            />
            <ListRow title="Lock now" onClick={() => lockNow().catch((e: Error) => notifications.show({ message: e.message }))} />
            <ListRow title="Change PIN" onClick={() => setForm('change')} />
            <ListRow title="Remove PIN" danger onClick={() => setForm('remove')} />
          </>
        ) : (
          <ListRow title="Set a PIN" subtitle="Ask for it when PeltyMail opens" onClick={() => setForm('set')} />
        )}
      </RowGroup>
      <RowGroup title="Start and close">
        <ListRow
          title={autostartLabel}
          subtitle="Get mail without opening the app first"
          chevron={false}
          right={<Switch checked={data.autostart} onChange={(e) => save({ autostart: e.currentTarget.checked })} aria-label={autostartLabel} />}
        />
        {row('start_hidden', 'Start in the background', 'No window after you log in')}
        {row('keep_running', 'Keep running when closed', 'New mail still arrives after you close the window')}
      </RowGroup>
      <RowGroup title="Notifications">
        {row('preview', 'Show sender and subject', 'Off: only says that there is something new')}
        {row('sound', 'Play a sound', 'With every notification')}
        {row('badge', 'Unread count on the icon', 'Where your system supports it')}
      </RowGroup>
      <Text fz={13} c="dimmed" px={4}>
        PeltyMail {data.version}
      </Text>
      <Sheet opened={!!form} onClose={() => setForm(null)} title={form === 'remove' ? 'Remove PIN' : form === 'change' ? 'Change PIN' : 'Set a PIN'}>
        {form && (
          <PinForm
            mode={form}
            page="/settings/computer"
            onDone={() => {
              setForm(null);
              void qc.invalidateQueries({ queryKey: ['desktop'] });
            }}
          />
        )}
      </Sheet>
    </>
  );
}
