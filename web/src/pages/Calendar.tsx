import { useMemo, useState } from 'react';
import { Button, Group, PasswordInput, Select, Stack, Text, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { IconChevronLeft, IconChevronRight, IconPlus, IconRefresh } from '@tabler/icons-react';
import dayjs from 'dayjs';
import { api } from '../lib/api';
import { useAccounts } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { Circle, Group as RowGroup, ListRow, Sheet } from '../components/ui';

type Cal = {
  id: number;
  name: string;
  color: string;
  source: string;
  external_url?: string | null;
  has_auth?: boolean;
  account_id?: number | null;
};
type Ev = {
  id: number;
  calendar_id: number;
  summary: string;
  description?: string | null;
  location?: string | null;
  start_at: number;
  end_at: number;
  all_day: boolean;
};

export function CalendarPage() {
  const qc = useQueryClient();
  const [cursor, setCursor] = useState(() => dayjs().startOf('month'));
  const [calId, setCalId] = useState<number | null>(null);
  const [editing, setEditing] = useState<Partial<Ev> & { open: boolean }>({ open: false });
  const [calOpen, setCalOpen] = useState(false);
  const [calForm, setCalForm] = useState({
    name: '',
    source: 'caldav',
    external_url: '',
    auth_user: '',
    auth_pass: '',
    account_id: '' as string,
    color: '#0a84ff',
  });
  const from = cursor.startOf('month').subtract(7, 'day').unix();
  const to = cursor.endOf('month').add(7, 'day').unix();

  const { data: accounts = [] } = useAccounts();
  const oauthAccounts = accounts.filter((a) => a.auth_type === 'google' || a.auth_type === 'microsoft');
  const passwordAccounts = accounts.filter((a) => a.auth_type === 'password' && !a.shared);
  const [adding, setAdding] = useState(false);
  const { data: calendars = [] } = useQuery({
    queryKey: ['calendars'],
    queryFn: () => api.get<Cal[]>('/calendars'),
  });
  const activeId = calId ?? calendars[0]?.id ?? null;
  const { data: events = [] } = useQuery({
    queryKey: ['events', activeId, from, to],
    enabled: !!activeId,
    queryFn: () => api.get<Ev[]>(`/calendars/${activeId}/events?from=${from}&to=${to}`),
  });

  const days = useMemo(() => {
    const start = cursor.startOf('month').startOf('week');
    return Array.from({ length: 42 }, (_, i) => start.add(i, 'day'));
  }, [cursor]);

  const save = useMutation({
    mutationFn: async () => {
      if (!activeId || !editing.summary?.trim()) throw new Error('Title required');
      const body = {
        summary: editing.summary.trim(),
        description: editing.description || null,
        location: editing.location || null,
        start_at: editing.start_at ?? dayjs().unix(),
        end_at: editing.end_at ?? dayjs().add(1, 'hour').unix(),
        all_day: !!editing.all_day,
      };
      if (editing.id) await api.put(`/events/${editing.id}`, body);
      else await api.post(`/calendars/${activeId}/events`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['events'] });
      setEditing({ open: false });
      notifications.show({ message: 'Event saved' });
    },
    onError: (e: Error) => notifications.show({ message: e.message }),
  });

  const sync = useMutation({
    mutationFn: () => api.post<{ synced: number; message: string }>(`/calendars/${activeId}/sync`),
    onSuccess: (r) => {
      qc.invalidateQueries({ queryKey: ['events'] });
      notifications.show({ message: r.message || `Synced ${r.synced}` });
    },
    onError: (e: Error) => notifications.show({ message: e.message }),
  });

  return (
    <AppFrame>
      <div className="pm-settings-page pm-prefs-page" style={{ width: 'min(960px, 100%)' }}>
        <header className="pm-prefs-head">
          <h1 className="pm-prefs-title">Calendar</h1>
          <Group gap={8}>
            <Circle label="Previous month" onClick={() => setCursor((c) => c.subtract(1, 'month'))}>
              <IconChevronLeft size={18} />
            </Circle>
            <Text fw={600} style={{ minWidth: 140, textAlign: 'center' }}>
              {cursor.format('MMMM YYYY')}
            </Text>
            <Circle label="Next month" onClick={() => setCursor((c) => c.add(1, 'month'))}>
              <IconChevronRight size={18} />
            </Circle>
            <Circle label="Sync" onClick={() => activeId && sync.mutate()} disabled={!activeId}>
              <IconRefresh size={18} />
            </Circle>
            <Circle label="Add calendar" onClick={() => setCalOpen(true)}>
              <IconPlus size={18} />
            </Circle>
            <Circle
              label="New event"
              primary
              onClick={() =>
                setEditing({
                  open: true,
                  summary: '',
                  start_at: dayjs().add(1, 'hour').startOf('hour').unix(),
                  end_at: dayjs().add(2, 'hour').startOf('hour').unix(),
                })
              }
            >
              <IconPlus size={18} />
            </Circle>
          </Group>
        </header>

        <Group gap={8} mb={12}>
          {calendars.map((c) => (
            <Button
              key={c.id}
              size="compact-sm"
              variant={c.id === activeId ? 'filled' : 'default'}
              onClick={() => setCalId(c.id)}
              leftSection={<span style={{ width: 8, height: 8, borderRadius: 99, background: c.color }} />}
            >
              {c.name}
              {c.source !== 'local' ? ` · ${c.source}` : ''}
            </Button>
          ))}
        </Group>

        <div className="pm-cal-grid">
          {['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'].map((d) => (
            <div key={d} className="pm-cal-dow">
              {d}
            </div>
          ))}
          {days.map((d) => {
            const dayEvents = events.filter((e) => dayjs.unix(e.start_at).isSame(d, 'day'));
            return (
              <button
                key={d.format('YYYY-MM-DD')}
                type="button"
                className="pm-cal-cell"
                data-muted={d.month() !== cursor.month() || undefined}
                data-today={d.isSame(dayjs(), 'day') || undefined}
                onClick={() =>
                  setEditing({
                    open: true,
                    summary: '',
                    start_at: d.hour(10).unix(),
                    end_at: d.hour(11).unix(),
                  })
                }
              >
                <span className="pm-cal-daynum">{d.date()}</span>
                <div className="pm-cal-events">
                  {dayEvents.slice(0, 3).map((e) => (
                    <span
                      key={e.id}
                      className="pm-cal-pill"
                      onClick={(ev) => {
                        ev.stopPropagation();
                        setEditing({ open: true, ...e });
                      }}
                    >
                      {e.summary}
                    </span>
                  ))}
                </div>
              </button>
            );
          })}
        </div>

        <RowGroup title="Upcoming" footer="Events in this month.">
          {events
            .slice()
            .sort((a, b) => a.start_at - b.start_at)
            .slice(0, 12)
            .map((e) => (
              <ListRow
                key={e.id}
                title={e.summary}
                subtitle={`${dayjs.unix(e.start_at).format('ddd D MMM · HH:mm')}${e.location ? ` · ${e.location}` : ''}`}
                onClick={() => setEditing({ open: true, ...e })}
              />
            ))}
          {events.length === 0 && <ListRow title="No events yet" subtitle="Create one or sync a calendar" chevron={false} />}
        </RowGroup>
      </div>

      <Sheet opened={editing.open} onClose={() => setEditing({ open: false })} title={editing.id ? 'Edit event' : 'New event'}>
        <Stack>
          <TextInput label="Title" value={editing.summary ?? ''} onChange={(e) => setEditing((x) => ({ ...x, summary: e.currentTarget.value }))} />
          <TextInput label="Location" value={editing.location ?? ''} onChange={(e) => setEditing((x) => ({ ...x, location: e.currentTarget.value }))} />
          <Textarea label="Notes" minRows={2} value={editing.description ?? ''} onChange={(e) => setEditing((x) => ({ ...x, description: e.currentTarget.value }))} />
          <TextInput
            label="Starts (unix for now)"
            description={dayjs.unix(editing.start_at ?? dayjs().unix()).format('YYYY-MM-DD HH:mm')}
            type="number"
            value={String(editing.start_at ?? '')}
            onChange={(e) => setEditing((x) => ({ ...x, start_at: Number(e.currentTarget.value) }))}
          />
          <TextInput
            label="Ends"
            description={dayjs.unix(editing.end_at ?? dayjs().unix()).format('YYYY-MM-DD HH:mm')}
            type="number"
            value={String(editing.end_at ?? '')}
            onChange={(e) => setEditing((x) => ({ ...x, end_at: Number(e.currentTarget.value) }))}
          />
          <Button size="lg" fullWidth loading={save.isPending} onClick={() => save.mutate()}>
            Save
          </Button>
          {editing.id ? (
            <Button
              size="lg"
              fullWidth
              variant="default"
              color="red"
              onClick={async () => {
                await api.del(`/events/${editing.id}`);
                qc.invalidateQueries({ queryKey: ['events'] });
                setEditing({ open: false });
              }}
            >
              Delete
            </Button>
          ) : null}
        </Stack>
      </Sheet>

      <Sheet opened={calOpen} onClose={() => setCalOpen(false)} title="Add calendar">
        <Stack>
          <TextInput label="Name" value={calForm.name} onChange={(e) => setCalForm((f) => ({ ...f, name: e.currentTarget.value }))} />
          <Select
            label="Source"
            data={[
              { value: 'local', label: 'Local' },
              { value: 'caldav', label: 'CalDAV' },
              { value: 'google', label: 'Google Calendar' },
              { value: 'microsoft', label: 'Microsoft Calendar' },
              { value: 'exchange', label: 'Exchange Server (EWS)' },
            ]}
            value={calForm.source}
            allowDeselect={false}
            onChange={(v) =>
              setCalForm((f) => ({
                ...f,
                source: v || 'local',
                account_id: v === 'exchange' ? (passwordAccounts[0] ? String(passwordAccounts[0].id) : 'manual') : '',
              }))
            }
          />
          {calForm.source === 'caldav' && (
            <>
              <TextInput
                label="CalDAV URL"
                description="Calendar collection URL from your provider"
                value={calForm.external_url}
                onChange={(e) => setCalForm((f) => ({ ...f, external_url: e.currentTarget.value }))}
              />
              <TextInput label="Username" value={calForm.auth_user} onChange={(e) => setCalForm((f) => ({ ...f, auth_user: e.currentTarget.value }))} />
              <PasswordInput label="Password" value={calForm.auth_pass} onChange={(e) => setCalForm((f) => ({ ...f, auth_pass: e.currentTarget.value }))} />
            </>
          )}
          {(calForm.source === 'google' || calForm.source === 'microsoft') && (
            <Select
              label="OAuth mailbox"
              description="Reconnect under Settings → Accounts if create/edit fails (needs calendar write consent)"
              placeholder={oauthAccounts.some((a) => a.auth_type === calForm.source) ? 'Choose mailbox' : `Link a ${calForm.source} mailbox first`}
              data={oauthAccounts
                .filter((a) => a.auth_type === calForm.source)
                .map((a) => ({ value: String(a.id), label: a.email }))}
              value={calForm.account_id || null}
              onChange={(v) => setCalForm((f) => ({ ...f, account_id: v || '' }))}
              allowDeselect={false}
            />
          )}
          {calForm.source === 'exchange' && (
            <>
              <Select
                label="Exchange mailbox"
                description="Uses the mailbox's Exchange login. Microsoft 365 / Outlook.com: pick Microsoft Calendar instead."
                data={[
                  ...passwordAccounts.map((a) => ({ value: String(a.id), label: a.email })),
                  { value: 'manual', label: 'Enter a login instead' },
                ]}
                value={calForm.account_id}
                onChange={(v) => setCalForm((f) => ({ ...f, account_id: v || 'manual' }))}
                allowDeselect={false}
              />
              {calForm.account_id === 'manual' && (
                <>
                  <TextInput
                    label="Username"
                    placeholder="you@company.com or DOMAIN\user"
                    autoCapitalize="none"
                    value={calForm.auth_user}
                    onChange={(e) => setCalForm((f) => ({ ...f, auth_user: e.currentTarget.value }))}
                  />
                  <PasswordInput label="Password" value={calForm.auth_pass} onChange={(e) => setCalForm((f) => ({ ...f, auth_pass: e.currentTarget.value }))} />
                </>
              )}
              <TextInput
                label="EWS URL (optional)"
                placeholder="Found automatically"
                description="e.g. https://mail.company.com/EWS/Exchange.asmx"
                autoCapitalize="none"
                value={calForm.external_url}
                onChange={(e) => setCalForm((f) => ({ ...f, external_url: e.currentTarget.value }))}
              />
            </>
          )}
          <Button
            size="lg"
            fullWidth
            loading={adding}
            onClick={async () => {
              setAdding(true);
              try {
                if (!calForm.name.trim()) throw new Error('Name required');
                if ((calForm.source === 'google' || calForm.source === 'microsoft') && !calForm.account_id) {
                  throw new Error('Choose an OAuth mailbox');
                }
                const exchange = calForm.source === 'exchange';
                const ownLogin = calForm.source === 'caldav' || (exchange && calForm.account_id === 'manual');
                if (exchange && ownLogin && (!calForm.auth_user.trim() || !calForm.auth_pass)) {
                  throw new Error('Choose an Exchange mailbox or enter a username and password');
                }
                const created = await api.post<Cal>('/calendars', {
                  name: calForm.name.trim(),
                  source: calForm.source,
                  color: exchange ? '#0078d4' : calForm.color,
                  account_id:
                    calForm.source === 'google' || calForm.source === 'microsoft' || (exchange && !ownLogin)
                      ? Number(calForm.account_id)
                      : null,
                  external_url: calForm.source === 'caldav' || exchange ? calForm.external_url || null : null,
                  auth_user: ownLogin ? calForm.auth_user || null : null,
                  auth_pass: ownLogin ? calForm.auth_pass || null : null,
                });
                if (exchange) {
                  const r = await api.post<{ message: string }>(`/calendars/${created.id}/sync`).catch(() => null);
                  if (r) notifications.show({ message: r.message });
                  setCalId(created.id);
                  qc.invalidateQueries({ queryKey: ['events'] });
                }
                qc.invalidateQueries({ queryKey: ['calendars'] });
                setCalOpen(false);
                setCalForm({ name: '', source: 'caldav', external_url: '', auth_user: '', auth_pass: '', account_id: '', color: '#0a84ff' });
                notifications.show({ message: 'Calendar added' });
              } catch (e) {
                notifications.show({ color: 'red', message: (e as Error).message });
              } finally {
                setAdding(false);
              }
            }}
          >
            Add
          </Button>
        </Stack>
      </Sheet>
    </AppFrame>
  );
}
