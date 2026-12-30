import { ActionIcon, Box, Switch } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQuery } from '@tanstack/react-query';
import { IconX } from '@tabler/icons-react';
import { api } from '../lib/api';
import { categoryLabel, type Category } from '../lib/inbox';
import { usePrefs } from '../hooks/data';
import { TAB_ICONS, useRefreshInbox } from './InboxTabs';
import { Group, ListRow } from './ui';

/** Inbox tabs on or off, and the senders the user moved. */
export function InboxSettings() {
  const { data: prefs, refetch } = usePrefs();
  const { data: moved = [] } = useQuery({ queryKey: ['senders'], queryFn: () => api.get<{ address: string; category: Category }[]>('/inbox/senders') });
  const refresh = useRefreshInbox();
  const on = prefs?.inbox_tabs !== false;
  return (
    <>
      <Group title="Inbox" footer="Mail from people comes first. Newsletters, receipts and notifications get tabs of their own. Mail is sorted by its sender and headers, without AI.">
        <Box className="pm-settings-switch">
          <Switch
            size="md"
            label="Sort the inbox into tabs"
            checked={on}
            onChange={async (e) => {
              await api.put('/prefs', { inbox_tabs: e.currentTarget.checked });
              void refetch();
            }}
          />
        </Box>
      </Group>
      {on && moved.length > 0 && (
        <Group title="Senders you moved">
          {moved.map((s) => {
            const Icon = TAB_ICONS[s.category];
            return (
              <ListRow
                key={s.address}
                icon={<Icon size={18} stroke={1.75} />}
                title={s.address}
                subtitle={categoryLabel(s.category)}
                right={
                  <ActionIcon
                    variant="subtle"
                    color="gray"
                    aria-label={`Sort ${s.address} automatically`}
                    title="Sort automatically"
                    onClick={() =>
                      api.put('/inbox/senders', { address: s.address, category: null }).then(refresh, (e: Error) => notifications.show({ color: 'red', message: e.message }))
                    }
                  >
                    <IconX size={16} />
                  </ActionIcon>
                }
              />
            );
          })}
        </Group>
      )}
    </>
  );
}
