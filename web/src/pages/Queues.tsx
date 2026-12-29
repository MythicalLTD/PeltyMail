import { Box, Group, Stack, Text, Title } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconAlarm, IconAlertTriangle, IconClock, IconMailQuestion, IconPencil, IconSend, IconSun, IconX } from '@tabler/icons-react';
import { api, type Followup, type SendInput } from '../lib/api';
import { useFollowups, useIdentities, useOutbox, useSnoozed } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { useCompose, whenLabel } from '../components/Compose';
import { Circle, EmptyState, Group as RowGroup, ListRow } from '../components/ui';

function Frame({ title, text, children }: { title: string; text: string; children: React.ReactNode }) {
  return (
    <AppFrame>
      <Box maw={720} mx="auto" px={{ base: 16, md: 32 }} pt={{ base: 12, md: 32 }} pb={32} className="pm-rise">
        <Title order={1} fz={28} mb={8} style={{ letterSpacing: '-0.03em' }}>
          {title}
        </Title>
        <Text fz={15} c="dimmed" mb={24}>
          {text}
        </Text>
        <Stack gap={24}>{children}</Stack>
      </Box>
    </AppFrame>
  );
}

export function OutboxPage() {
  const { data: items = [], isLoading, refetch } = useOutbox();
  const compose = useCompose();
  const qc = useQueryClient();

  const edit = async (id: number) => {
    try {
      const r = await api.del<{ message: SendInput }>(`/outbox/${id}`);
      compose({ mode: 'restore', restore: r.message });
      refetch();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  return (
    <Frame title="Scheduled" text="Messages waiting to be sent. Edit one to take it out of the queue.">
      {!isLoading && items.length === 0 && <EmptyState icon={<IconClock size={28} stroke={1.75} />} title="Nothing scheduled" text="Use the clock next to Send to send a message later." />}
      {items.length > 0 && (
        <RowGroup>
          {items.map((o) => (
            <ListRow
              key={o.id}
              icon={o.status === 'failed' ? <IconAlertTriangle size={18} color="var(--pm-negative)" /> : <IconClock size={18} stroke={1.75} />}
              title={o.subject || '(no subject)'}
              subtitle={o.status === 'failed' ? `Failed: ${o.error}` : `${whenLabel(new Date(o.send_at * 1000))} · to ${o.recipients}`}
              chevron={false}
              right={
                <Group gap={6} wrap="nowrap">
                  <Circle size={36} label="Edit" onClick={() => edit(o.id)}>
                    <IconPencil size={16} stroke={1.75} />
                  </Circle>
                  <Circle
                    size={36}
                    label={o.status === 'failed' ? 'Retry now' : 'Send now'}
                    onClick={async () => {
                      await api.post(`/outbox/${o.id}/send-now`);
                      notifications.show({ message: 'Sending…' });
                      setTimeout(() => {
                        refetch();
                        qc.invalidateQueries({ queryKey: ['messages'] });
                      }, 4000);
                    }}
                  >
                    <IconSend size={16} stroke={1.75} />
                  </Circle>
                </Group>
              }
            />
          ))}
        </RowGroup>
      )}
    </Frame>
  );
}

/** Sent messages someone should have answered. */
function WaitingForReply() {
  const { data: items = [], refetch } = useFollowups();
  const { data: identities = [] } = useIdentities();
  const compose = useCompose();
  if (items.length === 0) return null;

  const again = (f: Followup) => {
    const own = identities.filter((i) => i.account_id === f.account_id && !i.wildcard && i.can_send !== false);
    const from = own.find((i) => i.is_default) ?? own[0];
    if (!from) return notifications.show({ message: 'This account has no address to send from.' });
    // commas inside quoted names are no separators
    const hidden = f.recipients.startsWith('Bcc: ');
    const people = f.recipients.replace(/^Bcc: /, '').match(/(?:"[^"]*"|[^,"])+/g)?.map((t) => t.trim()).filter(Boolean) ?? [];
    compose({
      mode: 'restore',
      accountId: f.account_id,
      restore: {
        identity_id: from.id,
        to: hidden ? [] : people,
        cc: [],
        bcc: hidden ? people : [],
        subject: /^re:/i.test(f.subject) ? f.subject : `Re: ${f.subject}`,
        text: '',
        in_reply_to: f.message_id,
        references: [f.message_id],
        attachments: [],
      },
    });
  };

  return (
    <RowGroup title="Waiting for a reply" footer="A message leaves this list when somebody answers it.">
      {items.map((f) => (
        <ListRow
          key={f.id}
          icon={<IconMailQuestion size={18} stroke={1.75} color={f.reminded ? 'var(--pm-negative)' : undefined} />}
          title={f.subject || '(no subject)'}
          subtitle={`${f.reminded ? 'No reply since' : 'Sent'} ${whenLabel(new Date(f.sent_at * 1000))} · to ${f.recipients}${f.reminded ? '' : ` · reminder ${whenLabel(new Date(f.due_at * 1000))}`}`}
          chevron={false}
          right={
            <Group gap={6} wrap="nowrap">
              <Circle size={36} label="Write again" onClick={() => again(f)}>
                <IconPencil size={16} stroke={1.75} />
              </Circle>
              <Circle
                size={36}
                label="Stop waiting"
                onClick={async () => {
                  try {
                    await api.del(`/followups/${f.id}`);
                    refetch();
                  } catch (e) {
                    notifications.show({ message: (e as Error).message });
                  }
                }}
              >
                <IconX size={16} stroke={1.75} />
              </Circle>
            </Group>
          }
        />
      ))}
    </RowGroup>
  );
}

export function SnoozedPage() {
  const { data: items = [], isLoading, refetch } = useSnoozed();
  const { data: waiting = [] } = useFollowups();
  const qc = useQueryClient();
  return (
    <Frame title="Snoozed" text="These come back to your inbox, unread, at the time you picked.">
      {!isLoading && items.length === 0 && waiting.length === 0 && <EmptyState icon={<IconAlarm size={28} stroke={1.75} />} title="Nothing snoozed" text="Snooze a message to deal with it later." />}
      {items.length > 0 && (
        <RowGroup>
          {items.map((s) => (
            <ListRow
              key={s.id}
              icon={<IconAlarm size={18} stroke={1.75} />}
              title={s.subject || '(no subject)'}
              subtitle={`${s.sender} · back ${whenLabel(new Date(s.wake_at * 1000))}`}
              chevron={false}
              right={
                <Circle
                  size={36}
                  label="Unsnooze now"
                  onClick={async () => {
                    await api.del(`/snoozed/${s.id}`);
                    refetch();
                    qc.invalidateQueries({ queryKey: ['messages'] });
                    notifications.show({ message: 'Back in your inbox' });
                  }}
                >
                  <IconSun size={16} stroke={1.75} />
                </Circle>
              }
            />
          ))}
        </RowGroup>
      )}
      <WaitingForReply />
    </Frame>
  );
}
