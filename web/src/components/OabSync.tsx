import { Button, Stack, Text } from '@mantine/core';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api } from '../lib/api';
import { getDirectory, putDirectory, type LocalDirectory } from '../lib/offline';

export function useLocalDirectory(userId?: number, accountId?: number) {
  return useQuery({
    queryKey: ['local-oab', userId, accountId],
    queryFn: () => getDirectory(userId!, accountId!),
    enabled: !!userId && !!accountId,
    networkMode: 'always', staleTime: Infinity, gcTime: 0, retry: false,
  });
}

export function OabSync({ userId, accountId }: { userId: number; accountId: number }) {
  const qc = useQueryClient();
  const local = useLocalDirectory(userId, accountId);
  const sync = useMutation({
    networkMode: 'always', retry: false,
    mutationFn: async () => {
      if (!navigator.onLine) throw new Error('Go online to refresh this address book.');
      const response = await api.post<Omit<LocalDirectory, 'at'>>(`/accounts/${accountId}/oab`);
      const directory = { ...response, at: Date.now() };
      await putDirectory(userId, accountId, directory);
      await qc.invalidateQueries({ queryKey: ['local-oab', userId, accountId] });
    },
  });
  return <Stack gap="xs">
    <Button variant="default" loading={sync.isPending} onClick={() => sync.mutate()}>Refresh offline address book</Button>
    <Text size="sm" role="status">{sync.isPending ? 'Downloading address book…' : local.data ? `${local.data.entries.length} entries · Updated ${new Date(local.data.at).toLocaleString()}` : local.isLoading ? 'Checking local copy…' : local.isError ? 'Local cache unavailable.' : 'Not synced on this device.'}</Text>
    {sync.error && <Text size="sm" c="red" role="alert">{sync.error.message}</Text>}
  </Stack>;
}
