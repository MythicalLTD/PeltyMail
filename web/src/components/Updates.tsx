import { useEffect, useRef, useState } from 'react';
import { Button, Group, Progress, Select, SegmentedControl, Stack, Switch, Text } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery } from '@tanstack/react-query';
import { IconArrowBackUp, IconCalendarTime, IconClockHour4, IconCloudDownload, IconInfoCircle, IconRefresh, IconRocket } from '@tabler/icons-react';
import { api } from '../lib/api';
import { fromRelative } from '../lib/format';
import { useMe } from '../hooks/data';
import { Group as RowGroup, ListRow, Sheet } from './ui';
import { Markdown } from './Markdown';

type Channel = 'stable' | 'nightly';
type Phase = 'idle' | 'checking' | 'downloading' | 'installing' | 'restarting';

interface UpdateSettings {
  channel: Channel;
  auto_apply: boolean;
  check_hours: number;
  window_hour: number | null;
}

interface Release {
  channel: Channel;
  tag: string;
  version: string;
  commit: string | null;
  name: string;
  notes: string;
  url: string;
  published_at: string | null;
  asset: { name: string; url: string; size: number } | null;
}

interface UpdateInfo {
  current: { version: string; channel: string; commit: string; target: string };
  repo: string;
  settings: UpdateSettings;
  status: { phase: Phase; progress: number | null; last_check: string | null; latest: Release | null; available: boolean; error: string | null };
  blocked_reason: string | null;
  can_rollback: boolean;
  background_checks: boolean;
}

const PHASE_LABEL: Record<Phase, string> = {
  idle: '',
  checking: 'Checking for updates…',
  downloading: 'Downloading…',
  installing: 'Installing…',
  restarting: 'Restarting server…',
};

const INTERVALS = [1, 3, 6, 12, 24, 48, 168].map((h) => ({ value: String(h), label: h === 168 ? 'Weekly' : h === 24 ? 'Daily' : h === 48 ? 'Every 2 days' : `Every ${h} h` }));
const HOURS = [{ value: 'any', label: 'Any time' }, ...Array.from({ length: 24 }, (_, h) => ({ value: String(h), label: `${String(h).padStart(2, '0')}:00 UTC` }))];

const ago = (iso: string) => fromRelative(Math.floor(Date.parse(iso) / 1000));
const short = (sha: string | null | undefined) => (sha ? sha.slice(0, 7) : '');

export function UpdatesSection() {
  const { data: me } = useMe();
  const readOnly = !me?.is_admin && !me?.permissions?.includes('server.manage');
  // While an update runs (and the server restarts) poll quickly; otherwise rarely.
  const [polling, setPolling] = useState(false);
  const { data: info, refetch } = useQuery({
    queryKey: ['admin-update'],
    queryFn: () => api.get<UpdateInfo>('/admin/update'),
    refetchInterval: polling ? 1500 : 60_000,
    retry: polling ? true : 1,
  });
  const [busy, setBusy] = useState(false);
  const [notesOpen, setNotesOpen] = useState(false);
  const startVersion = useRef<string | null>(null);

  const phase = info?.status.phase ?? 'idle';
  const working = phase !== 'idle';

  useEffect(() => {
    if (working) setPolling(true);
  }, [working]);

  // After the restart the server reports a different build: reload so the new web UI is used.
  useEffect(() => {
    if (!info || !startVersion.current) return;
    const now = `${info.current.version}/${info.current.commit}`;
    if (now !== startVersion.current && info.status.phase === 'idle') {
      startVersion.current = null;
      setPolling(false);
      notifications.show({ color: 'teal', message: `Updated to ${info.current.version}. Reloading…` });
      setTimeout(() => window.location.reload(), 1200);
    } else if (info.status.phase === 'idle' && info.status.error) {
      startVersion.current = null;
      setPolling(false);
    }
  }, [info]);

  if (!info) return null;
  const { current, settings, status } = info;
  const latest = status.latest;

  const save = async (patch: Partial<UpdateSettings>) => {
    try {
      await api.put('/admin/update/settings', { ...settings, ...patch });
      refetch();
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    }
  };

  const run = async (path: string) => {
    setBusy(true);
    try {
      await api.post(path);
      refetch();
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  const startRestarting = (path: string) => {
    startVersion.current = `${current.version}/${current.commit}`;
    setPolling(true);
    run(path);
  };

  const install = () =>
    modals.openConfirmModal({
      title: `Install ${latest?.version}?`,
      children: (
        <Text size="sm">
          PeltyMail will download the update, replace the server and restart. Open connections reconnect automatically after a few seconds. The current version is kept so you can roll back.
        </Text>
      ),
      labels: { confirm: 'Install & restart', cancel: 'Cancel' },
      onConfirm: () => startRestarting('/admin/update/apply'),
    });

  const rollback = () =>
    modals.openConfirmModal({
      title: 'Roll back to the previous version?',
      children: <Text size="sm">The server and web UI are swapped with the copy kept by the last update, then the server restarts.</Text>,
      labels: { confirm: 'Roll back', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: () => startRestarting('/admin/update/rollback'),
    });

  const restart = () =>
    modals.openConfirmModal({
      title: 'Restart the server?',
      labels: { confirm: 'Restart', cancel: 'Cancel' },
      onConfirm: async () => {
        setPolling(true);
        await run('/admin/restart');
        setTimeout(() => setPolling(false), 15_000);
      },
    });

  const switching = latest && current.channel !== latest.channel && ['stable', 'nightly'].includes(current.channel);
  let statusLine: string;
  if (working) statusLine = PHASE_LABEL[phase];
  else if (status.error) statusLine = status.error;
  else if (status.available && latest) statusLine = switching ? `Switch to ${latest.channel}: ${latest.version}` : `Update available: ${latest.version}`;
  else if (status.last_check) statusLine = `Up to date · checked ${ago(status.last_check)}`;
  else statusLine = 'Not checked yet';

  return (
    <>
      <fieldset disabled={readOnly} style={{ border: 0, padding: 0, margin: 0, minWidth: 0, display: 'contents' }}>
      <RowGroup
        title="Updates"
        footer={
          info.blocked_reason ??
          (info.background_checks ? `Updates come from github.com/${info.repo}. Installing keeps the previous version for rollback.` : 'Background checks are off (PELTYMAIL_UPDATES=false); check manually.')
        }
      >
        <ListRow
          icon={<IconInfoCircle size={18} stroke={1.75} />}
          title={`PeltyMail ${current.version}`}
          subtitle={`${current.channel} · ${short(current.commit)} · ${current.target}`}
          chevron={false}
        />
        <ListRow
          icon={<IconCloudDownload size={18} stroke={1.75} />}
          title={statusLine}
          subtitle={
            working && status.progress != null ? (
              <Progress value={status.progress} size="sm" mt={6} animated />
            ) : latest ? (
              `${latest.name}${latest.published_at ? ` · ${ago(latest.published_at)}` : ''}${latest.asset ? '' : ' · no build for this platform'}`
            ) : undefined
          }
          onClick={latest && !working ? () => setNotesOpen(true) : undefined}
        />
        <div style={{ padding: '10px 14px' }}>
          <Group gap="xs">
            <Button size="xs" variant="default" leftSection={<IconRefresh size={14} />} loading={busy && phase === 'checking'} disabled={working} onClick={() => run('/admin/update/check')}>
              Check now
            </Button>
            {status.available && latest?.asset && !info.blocked_reason && (
              <Button size="xs" leftSection={<IconRocket size={14} />} disabled={working} onClick={install}>
                Install & restart
              </Button>
            )}
            {info.can_rollback && (
              <Button size="xs" variant="subtle" color="red" leftSection={<IconArrowBackUp size={14} />} disabled={working} onClick={rollback}>
                Roll back
              </Button>
            )}
            <Button size="xs" variant="subtle" disabled={working} onClick={restart}>
              Restart server
            </Button>
          </Group>
        </div>
      </RowGroup>

      <RowGroup title="Update settings">
        <div style={{ padding: '12px 14px' }}>
          <Stack gap={6}>
            <Text size="sm" fw={500}>
              Channel
            </Text>
            <SegmentedControl
              fullWidth
              value={settings.channel}
              onChange={(v) => save({ channel: v as Channel })}
              data={[
                { value: 'stable', label: 'Stable' },
                { value: 'nightly', label: 'Nightly' },
              ]}
            />
            <Text size="xs" c="dimmed">
              {settings.channel === 'stable' ? 'Tested releases (v1.2.3).' : 'Built every night from the latest main branch. Newest features, may break.'}
            </Text>
          </Stack>
        </div>
        <ListRow
          icon={<IconRocket size={18} stroke={1.75} />}
          title="Install updates automatically"
          subtitle="Download, install and restart without asking"
          chevron={false}
          right={<Switch checked={settings.auto_apply} disabled={!!info.blocked_reason} onChange={(e) => save({ auto_apply: e.currentTarget.checked })} aria-label="Install updates automatically" />}
        />
        <ListRow
          icon={<IconClockHour4 size={18} stroke={1.75} />}
          title="Check for updates"
          chevron={false}
          right={<Select w={150} size="xs" allowDeselect={false} data={INTERVALS} value={String(settings.check_hours)} onChange={(v) => v && save({ check_hours: Number(v) })} />}
        />
        <ListRow
          icon={<IconCalendarTime size={18} stroke={1.75} />}
          title="Install window"
          subtitle="Automatic installs only happen in this hour"
          chevron={false}
          right={
            <Select
              w={150}
              size="xs"
              allowDeselect={false}
              data={HOURS}
              value={settings.window_hour == null ? 'any' : String(settings.window_hour)}
              onChange={(v) => v && save({ window_hour: v === 'any' ? null : Number(v) })}
            />
          }
        />
      </RowGroup>

      </fieldset>
      <Sheet opened={notesOpen} onClose={() => setNotesOpen(false)} title={latest?.name ?? 'Release'}>
        <Stack>
          <Text size="sm" c="dimmed">
            {latest?.version}
            {latest?.commit ? ` · ${short(latest.commit)}` : ''}
            {latest?.asset ? ` · ${(latest.asset.size / 1024 / 1024).toFixed(1)} MB` : ''}
          </Text>
          {latest?.notes ? (
            <div style={{ maxHeight: 360, overflow: 'auto' }}>
              <Markdown source={latest.notes} force className="pm-md-notes" />
            </div>
          ) : (
            <Text size="sm" c="dimmed">
              No release notes.
            </Text>
          )}
          <Button component="a" href={latest?.url} target="_blank" rel="noreferrer" variant="default">
            Open on GitHub
          </Button>
        </Stack>
      </Sheet>
    </>
  );
}
