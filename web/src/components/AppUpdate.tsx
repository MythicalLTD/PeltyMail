import { useEffect, useRef, useState } from 'react';
import { Button, Group, Switch, Text } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { checkUpdate, getUpdate, installUpdate, isDesktopApp, versionLabel, type AppUpdate, type DesktopPrefs } from '../lib/desktop';
import { fromRelative } from '../lib/format';
import { Group as RowGroup, ListRow } from './ui';

const KEY = ['app-update'];
const working = (u?: AppUpdate) => u?.phase === 'checking' || u?.phase === 'downloading' || u?.phase === 'installing';

const useAppUpdate = () =>
  useQuery({
    queryKey: KEY,
    queryFn: getUpdate,
    enabled: isDesktopApp,
    refetchInterval: (q) => (working(q.state.data) ? 1000 : 60_000),
    retry: false,
  });

function RestartButton() {
  const [busy, setBusy] = useState(false);
  const restart = async () => {
    setBusy(true);
    try {
      await installUpdate();
      // the app goes away now
    } catch (e) {
      setBusy(false);
      // the connection may end before the answer: that is the restart
      if (!(e instanceof TypeError)) notifications.show({ title: 'Not updated', message: (e as Error).message });
    }
  };
  return (
    <Button size="xs" radius="xl" loading={busy} onClick={restart}>
      Restart now
    </Button>
  );
}

/** Desktop app: says once that a new version is waiting. */
export function UpdateNotice() {
  const { data } = useAppUpdate();
  const told = useRef<string | null>(null);
  const version = data?.phase === 'ready' ? data.version : null;
  useEffect(() => {
    if (!version || told.current === version) return;
    told.current = version;
    notifications.show({
      id: 'app-update',
      title: 'A new version is ready',
      message: (
        <Group justify="space-between" wrap="nowrap" mt={4}>
          <Text fz={13}>{versionLabel(version)}</Text>
          <RestartButton />
        </Group>
      ),
      autoClose: false,
    });
  }, [version]);
  return null;
}

/** Settings → This computer. */
export function UpdateSettings({ auto, onAuto }: { auto: boolean; onAuto: (prefs: Partial<DesktopPrefs>) => void }) {
  const qc = useQueryClient();
  const { data } = useAppUpdate();
  if (!data) return null;

  const look = async () => {
    try {
      qc.setQueryData(KEY, await checkUpdate());
      void qc.invalidateQueries({ queryKey: KEY });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };
  const next = data.version ? versionLabel(data.version) : 'A new version';
  const state = {
    off: { title: 'Built by hand', subtitle: 'This copy does not update itself' },
    idle: {
      title: 'Check for updates',
      subtitle: data.error ?? (data.checked ? `Up to date, checked ${fromRelative(data.checked)}` : 'Not checked yet'),
    },
    checking: { title: 'Checking for updates…', subtitle: '' },
    downloading: { title: `Downloading ${next}`, subtitle: `${data.progress ?? 0}%` },
    ready: { title: `${next} is ready`, subtitle: 'Restart PeltyMail to use it' },
    manual: { title: `${next} is available`, subtitle: 'Install it with your system’s updates, or download the package' },
    installing: { title: 'Installing…', subtitle: 'PeltyMail opens again by itself' },
  }[data.phase];

  return (
    <RowGroup title="Updates" footer={`This is ${versionLabel(data.current)}.`}>
      <ListRow
        title={state.title}
        subtitle={state.subtitle || undefined}
        chevron={false}
        onClick={data.phase === 'idle' ? () => void look() : undefined}
        right={
          data.phase === 'ready' ? (
            <RestartButton />
          ) : data.phase === 'manual' ? (
            <Button size="xs" radius="xl" variant="default" component="a" href={data.page} target="_blank" rel="noreferrer">
              Download
            </Button>
          ) : undefined
        }
      />
      {data.phase !== 'off' && (
        <ListRow
          title="Update automatically"
          subtitle="Downloads new versions in the background and asks before restarting"
          chevron={false}
          right={<Switch checked={auto} onChange={(e) => onAuto({ auto_update: e.currentTarget.checked })} aria-label="Update automatically" />}
        />
      )}
    </RowGroup>
  );
}
