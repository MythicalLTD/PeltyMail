import { Button, Checkbox, Group, Stack, Text } from '@mantine/core';
import { modals } from '@mantine/modals';
import { useQueryClient } from '@tanstack/react-query';
import { api, type Prefs } from './api';
import { usePrefs } from '../hooks/data';

/** Opens a delete confirm when prefs.confirm_delete is on; otherwise runs immediately. */
export function useConfirmDelete() {
  const { data: prefs } = usePrefs();
  const qc = useQueryClient();

  return (opts: { count?: number; forever?: boolean; onConfirm: () => void }) => {
    const count = opts.count ?? 1;
    if (prefs?.confirm_delete === false) {
      opts.onConfirm();
      return;
    }

    let dontAsk = false;
    const label = count === 1 ? 'this message' : `${count} messages`;

    modals.open({
      title: opts.forever ? 'Delete forever?' : 'Delete?',
      centered: true,
      children: (
        <Stack gap={16}>
          <Text fz={14} c="dimmed">
            {opts.forever ? (
              <>Permanently delete {label}? This cannot be undone.</>
            ) : (
              <>Move {label} to Trash?</>
            )}
          </Text>
          <Checkbox label="Don't ask again" onChange={(e) => (dontAsk = e.currentTarget.checked)} />
          <Group justify="flex-end" gap={8}>
            <Button variant="default" onClick={() => modals.closeAll()}>
              Cancel
            </Button>
            <Button
              color="red"
              onClick={async () => {
                if (dontAsk) {
                  const prev = qc.getQueryData<Prefs>(['prefs']);
                  if (prev) qc.setQueryData(['prefs'], { ...prev, confirm_delete: false });
                  try {
                    await api.put('/prefs', { confirm_delete: false });
                  } catch {
                    if (prev) qc.setQueryData(['prefs'], prev);
                  }
                }
                modals.closeAll();
                opts.onConfirm();
              }}
            >
              {opts.forever ? 'Delete forever' : 'Delete'}
            </Button>
          </Group>
        </Stack>
      ),
    });
  };
}
