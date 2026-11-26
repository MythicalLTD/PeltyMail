import { Box, Group, Stack, Text, Title } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconAlarm, IconAlertTriangle, IconClock, IconPencil, IconSend, IconSun } from '@tabler/icons-react';
import { api, type SendInput } from '../lib/api';
import { useOutbox, useSnoozed } from '../hooks/data';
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

export function SnoozedPage() {
  const { data: items = [], isLoading, refetch } = useSnoozed();
  const qc = useQueryClient();
  return (
    <Frame title="Snoozed" text="These come back to your inbox, unread, at the time you picked.">
      {!isLoading && items.length === 0 && <EmptyState icon={<IconAlarm size={28} stroke={1.75} />} title="Nothing snoozed" text="Snooze a message to deal with it later." />}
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
    </Frame>
  );
}
