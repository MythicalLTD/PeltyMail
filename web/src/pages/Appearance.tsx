import { useEffect, type ComponentType, type ReactNode } from 'react';
import { Box, SegmentedControl, Switch, useMantineColorScheme } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { api, type LookStyle, type Prefs } from '../lib/api';
import { bumpAvatars } from '../lib/avatars';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { applyLook } from '../components/Backdrop';
import { Group as RowGroup } from '../components/ui';
import { useAppName } from '../lib/brand';

type PageComp = ComponentType<{ title: string; back?: boolean; children: ReactNode }>;

export function AppearancePage({ Page }: { Page: PageComp }) {
  const appName = useAppName();
  const { colorScheme, setColorScheme } = useMantineColorScheme();
  const { data: prefs } = usePrefs();
  const savePrefs = useSavePrefs();
  const qc = useQueryClient();

  // Drop legacy Solid / Frost / scene backgrounds — keep Mail + Floating only.
  useEffect(() => {
    if (!prefs) return;
    const legacy = prefs.style === 'glass' || prefs.style === 'solid' || prefs.background !== 'none';
    if (!legacy) return;
    const style: LookStyle = prefs.style === 'float' ? 'float' : 'simple';
    const prev = prefs;
    qc.setQueryData(['prefs'], { ...prefs, style, background: 'none', glass_amount: 0 });
    applyLook({ style, background: 'none', glassAmount: 0 });
    api
      .put<Prefs>('/prefs', { style, background: 'none', glass_amount: 0 })
      .then((next) => qc.setQueryData(['prefs'], next))
      .catch((e) => {
        qc.setQueryData(['prefs'], prev);
        notifications.show({ message: (e as Error).message });
      });
  }, [prefs, qc]);

  const save = async (patch: Partial<Prefs>) => {
    const prev = qc.getQueryData<Prefs>(['prefs']);
    if (prev) qc.setQueryData(['prefs'], { ...prev, ...patch });
    if (patch.style) {
      applyLook({
        style: patch.style,
        background: 'none',
        glassAmount: 0,
      });
    }
    try {
      const next = await api.put<Prefs>('/prefs', { ...patch, background: 'none', glass_amount: 0 });
      qc.setQueryData(['prefs'], next);
    } catch (e) {
      if (prev) qc.setQueryData(['prefs'], prev);
      notifications.show({ message: (e as Error).message });
    }
  };

  const layout = prefs?.style === 'float' ? 'float' : 'simple';

  return (
    <Page title="Appearance" back>
      <RowGroup
        title="Layout"
        footer="Mail keeps the panes flush, edge to edge. Floating lifts the sidebar and panes with rounded cards."
      >
        <Box p={12}>
          <SegmentedControl
            fullWidth
            value={layout}
            onChange={(v) => save({ style: v as LookStyle })}
            data={[
              { value: 'simple', label: 'Mail' },
              { value: 'float', label: 'Floating' },
            ]}
          />
        </Box>
      </RowGroup>

      <RowGroup title="Theme" footer="Matches the system setting when you pick System.">
        <Box p={12}>
          <SegmentedControl
            fullWidth
            value={colorScheme}
            onChange={(v) => {
              const theme = v as 'light' | 'dark' | 'auto';
              setColorScheme(theme);
              savePrefs({ theme }).catch((e) => notifications.show({ message: (e as Error).message }));
            }}
            data={[
              { value: 'dark', label: 'Dark' },
              { value: 'light', label: 'Light' },
              { value: 'auto', label: 'System' },
            ]}
          />
        </Box>
      </RowGroup>

      <RowGroup
        title="Sender pictures"
        footer={`Looks up Gravatar, Libravatar and company icons through your ${appName} server, so senders never see your IP. Your own pictures always show.`}
      >
        <Box p={16}>
          <Switch
            size="md"
            label="Show sender pictures"
            checked={prefs?.remote_avatars ?? true}
            onChange={async (e) => {
              await save({ remote_avatars: e.currentTarget.checked });
              bumpAvatars();
            }}
          />
        </Box>
      </RowGroup>
    </Page>
  );
}
