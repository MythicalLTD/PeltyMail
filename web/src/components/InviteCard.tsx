import { useState } from 'react';
import { Anchor, Button, Group, Stack, Text } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconCalendarEvent, IconCalendarPlus, IconMapPin } from '@tabler/icons-react';
import { api, type Invite } from '../lib/api';
import { keys } from '../hooks/data';

function when(i: Invite) {
  if (!i.start) return '';
  // with a TZID the times are wall-clock in that zone; show them as written
  const opts: Intl.DateTimeFormatOptions = i.all_day
    ? { weekday: 'long', day: 'numeric', month: 'long', timeZone: 'UTC' }
    : { weekday: 'long', day: 'numeric', month: 'long', hour: '2-digit', minute: '2-digit', ...(i.tzid ? { timeZone: 'UTC' } : {}) };
  const start = new Date(i.start * 1000).toLocaleString(undefined, opts);
  if (!i.end || i.all_day) return start;
  const end = new Date(i.end * 1000).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', ...(i.tzid ? { timeZone: 'UTC' } : {}) });
  return `${start} – ${end}${i.tzid ? ` (${i.tzid})` : ''}`;
}

const LABEL: Record<string, string> = { ACCEPTED: 'You’re going', TENTATIVE: 'You said maybe', DECLINED: 'You declined' };

export function InviteCard({ invite, status, accountId, folder, uid }: { invite: Invite; status: string | null | undefined; accountId: number; folder: string; uid: number }) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const cancelled = invite.method === 'CANCEL';
  const canAnswer = invite.method === 'REQUEST';
  const link = invite.location && /^https?:\/\//.test(invite.location) ? invite.location : null;

  const answer = async (response: 'accepted' | 'tentative' | 'declined') => {
    setBusy(response);
    try {
      const r = await api.post<{ to: string }>(`/accounts/${accountId}/messages/${uid}/rsvp`, { folder, response });
      notifications.show({ message: `Reply sent to ${r.to}` });
      qc.invalidateQueries({ queryKey: keys.message(accountId, folder, uid) });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="pm-card pm-invite">
      <Group gap={14} wrap="nowrap" align="flex-start">
        <span className="pm-invite-date">
          {invite.start ? (
            <>
              <span>{new Date(invite.start * 1000).toLocaleString(undefined, { month: 'short', timeZone: invite.tzid || invite.all_day ? 'UTC' : undefined })}</span>
              <b>{new Date(invite.start * 1000).toLocaleString(undefined, { day: 'numeric', timeZone: invite.tzid || invite.all_day ? 'UTC' : undefined })}</b>
            </>
          ) : (
            <IconCalendarEvent size={22} />
          )}
        </span>
        <Stack gap={4} style={{ minWidth: 0, flex: 1 }}>
          <Text className="pm-eyebrow">{cancelled ? 'Event cancelled' : 'Invitation'}</Text>
          <Text fw={700} fz={18} lh={1.25} style={{ textDecoration: cancelled ? 'line-through' : undefined }}>
            {invite.summary || 'Untitled event'}
          </Text>
          <Text fz={14} c="dimmed">
            {when(invite)}
          </Text>
          {invite.location && (
            <Group gap={6} wrap="nowrap">
              <IconMapPin size={14} color="var(--pm-text-3)" style={{ flexShrink: 0 }} />
              {link ? (
                <Anchor href={link} target="_blank" rel="noopener noreferrer" fz={14} truncate>
                  {invite.location}
                </Anchor>
              ) : (
                <Text fz={14} truncate>
                  {invite.location}
                </Text>
              )}
            </Group>
          )}
          {invite.organizer && (
            <Text fz={13} c="dimmed">
              Organizer: {invite.organizer.name || invite.organizer.email} · {invite.attendees.length} guest{invite.attendees.length === 1 ? '' : 's'}
            </Text>
          )}
        </Stack>
      </Group>
      {canAnswer && (
        <>
          {status && status !== 'NEEDS-ACTION' && (
            <Text fz={13} fw={600} mt={14}>
              {LABEL[status] ?? status}
            </Text>
          )}
          <Group gap={8} mt={12} grow>
            <Button variant={status === 'ACCEPTED' ? 'filled' : 'default'} loading={busy === 'accepted'} onClick={() => answer('accepted')}>
              Yes
            </Button>
            <Button variant={status === 'TENTATIVE' ? 'filled' : 'default'} loading={busy === 'tentative'} onClick={() => answer('tentative')}>
              Maybe
            </Button>
            <Button variant={status === 'DECLINED' ? 'filled' : 'default'} loading={busy === 'declined'} onClick={() => answer('declined')}>
              No
            </Button>
          </Group>
        </>
      )}
      <Button
        component="a"
        href={`/api/accounts/${accountId}/messages/${uid}/invite.ics?folder=${encodeURIComponent(folder)}`}
        variant="subtle"
        color="gray"
        mt={8}
        fullWidth
        leftSection={<IconCalendarPlus size={16} />}
      >
        Add to calendar (.ics)
      </Button>
    </div>
  );
}
