import { useEffect, useState } from 'react';
import { Button, PasswordInput, Select, Stack, Switch, TagsInput, Text, TextInput } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { appServer, autostartLabel, disconnectServer, getDesktop, isLinux, lockNow, makeMailApp, saveDesktop, shortcuts, showPlace, setPin, type DesktopPrefs, type DesktopSettings as Settings } from '../lib/desktop';
import { useContacts } from '../hooks/data';
import { UpdateSettings } from './AppUpdate';
import { ServerForm } from './ServerConnect';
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

const toTime = (minutes: number) => `${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}`;

/** Saves when you leave the field, so half-typed times never count. */
function TimeRow({ title, value, onSave }: { title: string; value: number; onSave: (minutes: number) => void }) {
  const [text, setText] = useState(toTime(value));
  useEffect(() => setText(toTime(value)), [value]);
  const done = () => {
    const m = text.match(/^(\d\d):(\d\d)/);
    if (!m) return setText(toTime(value));
    const minutes = Number(m[1]) * 60 + Number(m[2]);
    if (minutes !== value) onSave(minutes);
  };
  return (
    <ListRow
      title={title}
      chevron={false}
      right={<TextInput type="time" w={130} aria-label={title} value={text} onChange={(e) => setText(e.currentTarget.value)} onBlur={done} />}
    />
  );
}

function ImportantPeople({ list, onSave }: { list: string[]; onSave: (list: string[]) => Promise<boolean> }) {
  const [people, setPeople] = useState(list);
  const [saving, setSaving] = useState(false);
  const { data: contacts = [] } = useContacts();
  const known = [...new Set(contacts.map((c) => c.email.toLowerCase()).filter(Boolean))];
  return (
    <Stack>
      <TagsInput
        label="Email addresses"
        description="Use @example.com for everyone at a company."
        size="md"
        value={people}
        onChange={(list) => setPeople([...new Set(list.flatMap((t) => t.split(/[,;\s]+/)).filter(Boolean))])}
        data={known}
        limit={8}
        acceptValueOnBlur
        splitChars={[',', ';', ' ']}
        data-autofocus
      />
      <Button
        size="lg"
        fullWidth
        loading={saving}
        onClick={async () => {
          setSaving(true);
          if (!(await onSave(people))) setSaving(false);
        }}
      >
        Save
      </Button>
    </Stack>
  );
}

export function DesktopSettings() {
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ['desktop'], queryFn: getDesktop, refetchOnWindowFocus: 'always' });
  const [form, setForm] = useState<'set' | 'change' | 'remove' | null>(null);

  const [connecting, setConnecting] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [choosing, setChoosing] = useState(false);

  const leave = async () => {
    setLeaving(true);
    try {
      await disconnectServer();
    } catch (e) {
      setLeaving(false);
      notifications.show({ message: (e as Error).message });
    }
  };

  const save = async (change: { autostart?: boolean; important?: string[]; prefs?: Partial<DesktopPrefs> }) => {
    try {
      qc.setQueryData<Settings>(['desktop'], await saveDesktop(change));
      return true;
    } catch (e) {
      notifications.show({ message: (e as Error).message });
      return false;
    }
  };
  if (!data) return null;
  const { prefs } = data;

  const row = (key: Exclude<keyof DesktopPrefs, 'lock_after' | 'quiet_from' | 'quiet_to' | 'compose_shortcut'>, title: string, subtitle: string) => (
    <ListRow
      title={title}
      subtitle={subtitle}
      chevron={false}
      right={<Switch checked={prefs[key]} onChange={(e) => save({ prefs: { [key]: e.currentTarget.checked } })} aria-label={title} />}
    />
  );

  return (
    <>
      <RowGroup
        title="PeltyMail server"
        footer={
          data.server
            ? 'Mailboxes you added on this computer keep working. You can go back and forth in the sidebar.'
            : 'Use the same mailboxes, rules and settings as in your browser. Mailboxes on this computer keep working next to it.'
        }
      >
        {data.server ? (
          <>
            <ListRow title={data.server.name} subtitle={`${data.server.email} · ${data.server.url.replace(/^https?:\/\//, '')}`} chevron={false} />
            <ListRow title={appServer ? 'Show the mailboxes on this computer' : 'Show the mailboxes of the server'} onClick={() => showPlace(!!appServer).catch((e: Error) => notifications.show({ message: e.message }))} />
            <ListRow title={leaving ? 'Disconnecting…' : 'Disconnect'} danger onClick={() => !leaving && void leave()} />
          </>
        ) : (
          <ListRow title="Connect to a server" subtitle="Sign in through your browser" onClick={() => setConnecting(true)} />
        )}
      </RowGroup>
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
      <RowGroup title="Writing from other programs">
        {data.mail_app !== null && (
          <ListRow
            title="Open email links with PeltyMail"
            subtitle={data.mail_app ? 'PeltyMail is your default mail app' : 'Links to an address start a new message here'}
            chevron={!data.mail_app}
            onClick={
              data.mail_app
                ? undefined
                : () =>
                    makeMailApp()
                      .then(() => setTimeout(() => void qc.invalidateQueries({ queryKey: ['desktop'] }), 1500))
                      .catch((e: Error) => notifications.show({ message: e.message }))
            }
          />
        )}
        <ListRow
          title="New message shortcut"
          subtitle={isLinux ? 'From any program. Needs an X11 session' : 'Works in any program'}
          chevron={false}
          right={
            <Select
              w={150}
              aria-label="New message shortcut"
              allowDeselect={false}
              value={prefs.compose_shortcut}
              onChange={(v) => save({ prefs: { compose_shortcut: v ?? '' } })}
              data={shortcuts}
            />
          }
        />
      </RowGroup>
      <RowGroup title="Notifications">
        {row('preview', 'Show sender and subject', 'Off: only says that there is something new')}
        {row('sound', 'Play a sound', 'With every notification')}
        {row('badge', 'Unread count on the icon', 'Where your system supports it')}
      </RowGroup>
      <RowGroup title="Quiet hours" footer="Mail still arrives. Once the quiet hours are over, you get a summary of what is still unread.">
        {row('quiet', 'Every night', 'No notifications between two times')}
        {prefs.quiet && (
          <>
            <TimeRow title="From" value={prefs.quiet_from} onSave={(m) => void save({ prefs: { quiet_from: m } })} />
            <TimeRow title="Until" value={prefs.quiet_to} onSave={(m) => void save({ prefs: { quiet_to: m } })} />
          </>
        )}
        {row('quiet_weekend', 'On weekends', 'All of Saturday and Sunday')}
      </RowGroup>
      <RowGroup title="Important people">
        <ListRow
          title="Choose people"
          subtitle={data.important.length ? data.important.join(', ') : 'Nobody yet'}
          onClick={() => setChoosing(true)}
        />
        {data.important.length > 0 && (
          <>
            {row('quiet_important', 'Always let them through', 'Also during quiet hours')}
            {row('only_important', 'Only notify about them', 'Mail from everyone else arrives silently')}
          </>
        )}
      </RowGroup>
      <UpdateSettings auto={prefs.auto_update} onAuto={(p) => save({ prefs: p })} />
      <Sheet opened={connecting} onClose={() => setConnecting(false)} title="Connect to a server">
        <ServerForm />
      </Sheet>
      <Sheet opened={choosing} onClose={() => setChoosing(false)} title="Important people">
        <ImportantPeople
          list={data.important}
          onSave={async (important) => {
            // with nobody left, "only them" would mean no notifications at all
            const ok = await save({ important, prefs: important.length ? undefined : { only_important: false } });
            if (ok) setChoosing(false);
            return ok;
          }}
        />
      </Sheet>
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
