import { useSlide } from '../components/ListMotion';
import { useMemo, useState } from 'react';
import { Button, Group, PasswordInput, Select, Stack, Switch, Text, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useMutation, useQueries, useQuery, useQueryClient } from '@tanstack/react-query';
import { IconChevronLeft, IconChevronRight, IconPlus, IconRefresh } from '@tabler/icons-react';
import dayjs, { type Dayjs } from 'dayjs';
import { api } from '../lib/api';
import { covers, daySpan, toSpan } from '../lib/calendarDays';
import { exchangeLogins, useAccounts } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { Circle, Sheet } from '../components/ui';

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
  rrule?: string | null;
};
type Draft = {
  id?: number;
  calendar_id: number | null;
  summary: string;
  location: string;
  description: string;
  all_day: boolean;
  startDay: string;
  startTime: string;
  endDay: string;
  endTime: string;
  rrule?: string | null;
};

const HIDDEN_KEY = 'pm-calendars-hidden';
const iso = (d: Dayjs) => d.format('YYYY-MM-DD');
const byTime = (a: Ev, b: Ev) => Number(b.all_day) - Number(a.all_day) || a.start_at - b.start_at;

function timeLabel(e: Ev, day: string) {
  if (e.all_day) return ['All day', ''];
  const [first, last] = daySpan(e);
  const hm = (ts: number) => dayjs.unix(ts).format('HH:mm');
  if (first < day && day < last) return ['All day', ''];
  return [first < day ? '…' : hm(e.start_at), last > day ? '…' : hm(e.end_at)];
}

export function CalendarPage() {
  const qc = useQueryClient();
  const today = iso(dayjs());
  const [cursor, setCursor] = useState(() => dayjs().startOf('month'));
  const [day, setDay] = useState(today);
  const gridRef = useSlide<HTMLDivElement>(cursor.valueOf());
  const agendaRef = useSlide<HTMLElement>(dayjs(day).valueOf());
  const [draft, setDraft] = useState<Draft | null>(null);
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
  const [adding, setAdding] = useState(false);
  const [hidden, setHidden] = useState<Set<number>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem(HIDDEN_KEY) || '[]') as number[]);
    } catch {
      return new Set();
    }
  });
  const toggleCalendar = (id: number) => {
    const next = new Set(hidden);
    if (!next.delete(id)) next.add(id);
    setHidden(next);
    try {
      localStorage.setItem(HIDDEN_KEY, JSON.stringify([...next]));
    } catch {
      /* storage unavailable: applies to this visit */
    }
  };

  const { data: accounts = [] } = useAccounts();
  const oauthAccounts = accounts.filter((a) => a.auth_type === 'google' || a.auth_type === 'microsoft');
  const passwordAccounts = exchangeLogins(accounts);
  const { data: calendars = [] } = useQuery({
    queryKey: ['calendars'],
    queryFn: () => api.get<Cal[]>('/calendars'),
  });

  // six Monday-first weeks around the month
  const days = useMemo(() => {
    const first = cursor.subtract((cursor.day() + 6) % 7, 'day');
    return Array.from({ length: 42 }, (_, i) => first.add(i, 'day'));
  }, [cursor]);
  const from = days[0].subtract(1, 'day').unix();
  const to = days[41].add(2, 'day').unix();
  const shown = calendars.filter((c) => !hidden.has(c.id));
  const results = useQueries({
    queries: shown.map((c) => ({
      queryKey: ['events', c.id, from, to],
      queryFn: () => api.get<Ev[]>(`/calendars/${c.id}/events?from=${from}&to=${to}`),
    })),
  });
  const failed = results.find((r) => r.isError)?.error as Error | undefined;
  const events = results.flatMap((r) => r.data ?? []).sort(byTime);
  const colorOf = (e: Ev) => calendars.find((c) => c.id === e.calendar_id)?.color || 'var(--pm-accent)';
  const selected = dayjs(day);
  const agenda = events.filter((e) => covers(e, day));

  const go = (d: Dayjs) => {
    setDay(iso(d));
    setCursor(d.startOf('month'));
  };
  const goMonth = (n: number) => {
    const m = cursor.add(n, 'month');
    go(m.isSame(dayjs(), 'month') ? dayjs() : m);
  };

  const create = (on: string) => {
    const now = dayjs();
    const start = dayjs(`${on}T${on === today && now.hour() < 23 ? now.add(1, 'hour').format('HH') : '10'}:00`);
    const end = start.add(1, 'hour');
    setDraft({
      calendar_id: shown[0]?.id ?? calendars[0]?.id ?? null,
      summary: '',
      location: '',
      description: '',
      all_day: false,
      startDay: iso(start),
      startTime: start.format('HH:mm'),
      endDay: iso(end),
      endTime: end.format('HH:mm'),
    });
  };
  const edit = (e: Ev) => {
    const [first, last] = daySpan(e);
    setDraft({
      id: e.id,
      calendar_id: e.calendar_id,
      summary: e.summary,
      location: e.location ?? '',
      description: e.description ?? '',
      all_day: e.all_day,
      startDay: first,
      startTime: e.all_day ? '10:00' : dayjs.unix(e.start_at).format('HH:mm'),
      endDay: e.all_day ? last : iso(dayjs.unix(e.end_at)),
      endTime: e.all_day ? '11:00' : dayjs.unix(e.end_at).format('HH:mm'),
      rrule: e.rrule,
    });
  };
  const patch = (p: Partial<Draft>) => setDraft((d) => d && { ...d, ...p });

  const save = useMutation({
    mutationFn: async (d: Draft) => {
      if (!d.summary.trim()) throw new Error('Give the event a title');
      if (!d.calendar_id) throw new Error('Add a calendar first');
      const span = toSpan(d.startDay, d.startTime, d.endDay, d.endTime, d.all_day);
      if (!Number.isFinite(span.start_at) || !Number.isFinite(span.end_at)) throw new Error('Pick a date and time');
      if (span.end_at <= span.start_at) throw new Error('The event must end after it starts');
      const body = { summary: d.summary.trim(), description: d.description || null, location: d.location || null, rrule: d.rrule ?? null, ...span };
      if (d.id) await api.put(`/events/${d.id}`, body);
      else await api.post(`/calendars/${d.calendar_id}/events`, body);
    },
    onSuccess: (_, d) => {
      qc.invalidateQueries({ queryKey: ['events'] });
      setDraft(null);
      go(dayjs(d.startDay));
      notifications.show({ message: 'Event saved' });
    },
    onError: (e: Error) => notifications.show({ color: 'red', message: e.message }),
  });
  const remove = useMutation({
    mutationFn: (id: number) => api.del(`/events/${id}`),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['events'] });
      setDraft(null);
    },
    onError: (e: Error) => notifications.show({ color: 'red', message: e.message }),
  });

  const remote = calendars.filter((c) => c.source !== 'local');
  const sync = useMutation({
    mutationFn: async () => {
      const done = await Promise.allSettled(remote.map((c) => api.post(`/calendars/${c.id}/sync`)));
      const bad = done.flatMap((r, i) => (r.status === 'rejected' ? [`${remote[i].name}: ${(r.reason as Error).message}`] : []));
      if (bad.length) throw new Error(bad.join('\n'));
    },
    onSuccess: () => notifications.show({ message: 'Calendars are up to date' }),
    onError: (e: Error) => notifications.show({ color: 'red', title: 'Could not sync', message: e.message }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['events'] }),
  });

  return (
    <AppFrame>
      <div className="pm-cal">
        <header className="pm-cal-head">
          <h1 className="pm-prefs-title">
            {cursor.format('MMMM')} <span>{cursor.format('YYYY')}</span>
          </h1>
          <div className="pm-cal-nav">
            <Circle label="Previous month" size={40} onClick={() => goMonth(-1)}>
              <IconChevronLeft size={18} />
            </Circle>
            <button type="button" className="pm-chip" onClick={() => go(dayjs())}>
              Today
            </button>
            <Circle label="Next month" size={40} onClick={() => goMonth(1)}>
              <IconChevronRight size={18} />
            </Circle>
          </div>
          <div className="pm-cal-actions">
            {remote.length > 0 && (
              <Circle label="Sync calendars" size={40} disabled={sync.isPending} onClick={() => sync.mutate()}>
                <IconRefresh size={18} className={sync.isPending ? 'pm-spin' : undefined} />
              </Circle>
            )}
            <Circle label="New event" size={40} primary onClick={() => create(day)}>
              <IconPlus size={20} />
            </Circle>
          </div>
        </header>

        <div className="pm-cal-list" role="group" aria-label="Calendars">
          {calendars.map((c) => (
            <button key={c.id} type="button" className="pm-cal-toggle" aria-pressed={!hidden.has(c.id)} onClick={() => toggleCalendar(c.id)} style={{ ['--cal' as string]: c.color }}>
              <i aria-hidden />
              <span>{c.name}</span>
            </button>
          ))}
          <button type="button" className="pm-cal-toggle" onClick={() => setCalOpen(true)}>
            <IconPlus size={14} stroke={2.2} aria-hidden />
            <span>Add calendar</span>
          </button>
        </div>
        {failed && (
          <Text fz={13} c="red" role="alert">
            Some events could not be loaded: {failed.message}
          </Text>
        )}

        <div className="pm-cal-body">
          <div className="pm-cal-grid" ref={gridRef}>
            {days.slice(0, 7).map((d) => (
              <div key={d.day()} className="pm-cal-dow">
                {d.format('ddd')}
              </div>
            ))}
            {days.map((d) => {
              const key = iso(d);
              const list = events.filter((e) => covers(e, key));
              return (
                <button
                  key={key}
                  type="button"
                  className="pm-cal-cell"
                  data-muted={d.month() !== cursor.month() || undefined}
                  data-today={key === today || undefined}
                  aria-pressed={key === day}
                  aria-label={`${d.format('dddd D MMMM')}, ${list.length} event${list.length === 1 ? '' : 's'}`}
                  onClick={() => setDay(key)}
                  onDoubleClick={() => create(key)}
                >
                  <span className="pm-cal-daynum">{d.date()}</span>
                  <span className="pm-cal-events">
                    {list.slice(0, 3).map((e) => (
                      <span key={e.id} className="pm-cal-pill" data-allday={e.all_day || undefined} style={{ ['--cal' as string]: colorOf(e) }}>
                        {!e.all_day && <b className="pm-num">{timeLabel(e, key)[0]}</b>}
                        <span>{e.summary}</span>
                      </span>
                    ))}
                    {list.length > 3 && <span className="pm-cal-more">+{list.length - 3} more</span>}
                  </span>
                </button>
              );
            })}
          </div>

          <section ref={agendaRef} className="pm-cal-agenda" aria-label="Events on the selected day">
            <h2>
              {day === today ? 'Today' : selected.format('dddd')}
              <span>{selected.format('D MMMM')}</span>
            </h2>
            {agenda.map((e) => {
              const [a, b] = timeLabel(e, day);
              return (
                <button key={e.id} type="button" className="pm-cal-event" onClick={() => edit(e)} style={{ ['--cal' as string]: colorOf(e) }}>
                  <span className="pm-cal-when pm-num">
                    <b>{a}</b>
                    {b}
                  </span>
                  <span className="pm-cal-what">
                    <b>{e.summary}</b>
                    {e.location && <span>{e.location}</span>}
                  </span>
                </button>
              );
            })}
            {agenda.length === 0 && <p>Nothing planned.</p>}
            <button type="button" className="pm-cal-new" onClick={() => create(day)}>
              <IconPlus size={16} stroke={2} /> New event
            </button>
          </section>
        </div>
      </div>

      <Sheet opened={!!draft} onClose={() => setDraft(null)} title={draft?.id ? 'Edit event' : 'New event'}>
        {draft && (
          <Stack>
            <TextInput label="Title" data-autofocus value={draft.summary} onChange={(e) => patch({ summary: e.currentTarget.value })} />
            <Switch label="All day" checked={draft.all_day} onChange={(e) => patch({ all_day: e.currentTarget.checked })} />
            <Group grow wrap="nowrap" gap={10}>
              <TextInput
                label="Starts"
                type="date"
                value={draft.startDay}
                onChange={(e) => {
                  const v = e.currentTarget.value;
                  patch({ startDay: v, endDay: draft.endDay < v || draft.endDay === draft.startDay ? v : draft.endDay });
                }}
              />
              {!draft.all_day && <TextInput label="Time" type="time" value={draft.startTime} onChange={(e) => patch({ startTime: e.currentTarget.value })} />}
            </Group>
            <Group grow wrap="nowrap" gap={10}>
              <TextInput label="Ends" type="date" min={draft.startDay} value={draft.endDay} onChange={(e) => patch({ endDay: e.currentTarget.value })} />
              {!draft.all_day && <TextInput label="Time" type="time" value={draft.endTime} onChange={(e) => patch({ endTime: e.currentTarget.value })} />}
            </Group>
            {!draft.id && calendars.length > 1 && (
              <Select
                label="Calendar"
                allowDeselect={false}
                data={calendars.map((c) => ({ value: String(c.id), label: c.name }))}
                value={draft.calendar_id ? String(draft.calendar_id) : null}
                onChange={(v) => patch({ calendar_id: Number(v) })}
              />
            )}
            <TextInput label="Location" value={draft.location} onChange={(e) => patch({ location: e.currentTarget.value })} />
            <Textarea label="Notes" autosize minRows={2} maxRows={8} value={draft.description} onChange={(e) => patch({ description: e.currentTarget.value })} />
            <Button size="lg" fullWidth loading={save.isPending} onClick={() => save.mutate(draft)}>
              Save
            </Button>
            {draft.id && (
              <Button size="lg" fullWidth variant="light" color="red" loading={remove.isPending} onClick={() => remove.mutate(draft.id!)}>
                Delete
              </Button>
            )}
          </Stack>
        )}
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
