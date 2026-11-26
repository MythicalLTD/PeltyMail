import { useRef, useState, type ComponentType, type ReactNode } from 'react';
import { Box, Group, SegmentedControl, Slider, Switch, Text, useMantineColorScheme } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconPhotoPlus, IconTrash } from '@tabler/icons-react';
import { api, type Background, type LookStyle, type Prefs } from '../lib/api';
import { bumpAvatars } from '../lib/avatars';
import { useMe, usePrefs } from '../hooks/data';
import { Scene, applyLook } from '../components/Backdrop';
import { Group as RowGroup, ListRow } from '../components/ui';
export const BG_NAMES: Record<Background, string> = {
  none: 'Solid',
  mesh: 'Mesh',
  aurora: 'Aurora',
  grain: 'Grain',
  dots: 'Dots',
  custom: 'Your photo',
};

const ORDER: Background[] = ['mesh', 'aurora', 'grain', 'dots', 'none', 'custom'];

type PageComp = ComponentType<{ title: string; back?: boolean; children: ReactNode }>;

export function AppearancePage({ Page }: { Page: PageComp }) {
  const { colorScheme, setColorScheme } = useMantineColorScheme();
  const { data: prefs } = usePrefs();
  const { data: me } = useMe();
  const qc = useQueryClient();
  const file = useRef<HTMLInputElement>(null);
  const [uploading, setUploading] = useState(false);

  const save = async (patch: Partial<Prefs>) => {
    // instant preview, then persist
    const prev = qc.getQueryData<Prefs>(['prefs']);
    if (prev) qc.setQueryData(['prefs'], { ...prev, ...patch });
    applyLook({
      ...(patch.background ? { background: patch.background } : {}),
      ...(patch.style ? { style: patch.style } : {}),
      ...(patch.glass_amount != null ? { glassAmount: patch.glass_amount } : {}),
      ...(patch.bg_dim != null ? { bgDim: patch.bg_dim } : {}),
    });
    try {
      const next = await api.put<Prefs>('/prefs', patch);
      qc.setQueryData(['prefs'], next);
    } catch (e) {
      if (prev) qc.setQueryData(['prefs'], prev);
      notifications.show({ message: (e as Error).message });
    }
  };

  const upload = async (f: File | undefined) => {
    if (!f) return;
    setUploading(true);
    try {
      const r = await api.upload<{ background: number }>('/me/background', f);
      await qc.invalidateQueries({ queryKey: ['me'] });
      applyLook({ background: 'custom', bgVersion: r.background });
      await qc.invalidateQueries({ queryKey: ['prefs'] });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setUploading(false);
      if (file.current) file.current.value = '';
    }
  };

  const removePhoto = async () => {
    await api.del('/me/background');
    applyLook({ background: 'mesh', bgVersion: null });
    await qc.invalidateQueries({ queryKey: ['me'] });
    await qc.invalidateQueries({ queryKey: ['prefs'] });
  };

  const current = prefs?.background ?? 'mesh';
  const photo = me?.background ? `/api/me/background?v=${me.background}` : undefined;

  return (
    <Page title="Appearance" back>
      <RowGroup
        title="Style"
        footer="Glass: frosted bars, buttons and sheets. Solid: opaque cards over the background. Simple: plain black and white, no background, no effects."
      >
        <Box p={12}>
          <SegmentedControl
            fullWidth
            value={prefs?.style ?? 'glass'}
            onChange={(v) => save({ style: v as LookStyle })}
            data={[
              { value: 'glass', label: 'Glass' },
              { value: 'solid', label: 'Solid' },
              { value: 'simple', label: 'Simple' },
            ]}
          />
        </Box>
      </RowGroup>

      {(prefs?.style ?? 'glass') === 'glass' && (
        <RowGroup title="Glass amount" footer="Low is a light tint. High is a heavier frost on bars and sheets.">
          <Box px={16} py={14}>
            <Group justify="space-between" mb={8}>
              <Text fz={13} c="dimmed">
                Soft
              </Text>
              <Text fz={13} className="pm-num" c="dimmed">
                {prefs?.glass_amount ?? 55}
              </Text>
              <Text fz={13} c="dimmed">
                Heavy
              </Text>
            </Group>
            <Slider
              min={0}
              max={100}
              step={5}
              value={prefs?.glass_amount ?? 55}
              onChange={(v) => {
                const prev = qc.getQueryData<Prefs>(['prefs']);
                if (prev) qc.setQueryData(['prefs'], { ...prev, glass_amount: v });
                applyLook({ glassAmount: v });
              }}
              onChangeEnd={(v) => save({ glass_amount: v })}
              label={null}
            />
          </Box>
        </RowGroup>
      )}

      <RowGroup title="Theme">
        <Box p={12}>
          <SegmentedControl
            fullWidth
            value={colorScheme}
            onChange={(v) => setColorScheme(v as 'light' | 'dark' | 'auto')}
            data={[
              { value: 'dark', label: 'Dark' },
              { value: 'light', label: 'Light' },
              { value: 'auto', label: 'System' },
            ]}
          />
        </Box>
      </RowGroup>

      {prefs?.style !== 'simple' && (
        <>
      <RowGroup title="Background dim" footer="When a photo or scene feels too loud, push this up so the UI stays readable.">
        <Box px={16} py={14}>
          <Group justify="space-between" mb={8}>
            <Text fz={13} c="dimmed">
              Vivid
            </Text>
            <Text fz={13} className="pm-num" c="dimmed">
              {prefs?.bg_dim ?? 55}
            </Text>
            <Text fz={13} c="dimmed">
              Quiet
            </Text>
          </Group>
          <Slider
            min={0}
            max={100}
            step={5}
            value={prefs?.bg_dim ?? 55}
            onChange={(v) => {
              const prev = qc.getQueryData<Prefs>(['prefs']);
              if (prev) qc.setQueryData(['prefs'], { ...prev, bg_dim: v });
              applyLook({ bgDim: v });
            }}
            onChangeEnd={(v) => save({ bg_dim: v })}
            label={null}
          />
        </Box>
      </RowGroup>

      <div>
        <Text className="pm-eyebrow" px={4} mb={8}>
          Background
        </Text>
        <div className="pm-bg-tiles">
          {ORDER.map((bg) => {
            const isCustom = bg === 'custom';
            const empty = isCustom && !photo;
            return (
              <button
                key={bg}
                type="button"
                className="pm-bg-tile"
                data-active={current === bg}
                onClick={() => (empty ? file.current?.click() : save({ background: bg }))}
                aria-label={BG_NAMES[bg]}
              >
                {empty ? (
                  <span style={{ position: 'absolute', inset: 0, display: 'grid', placeItems: 'center', color: 'var(--pm-text-2)' }}>
                    <IconPhotoPlus size={26} stroke={1.5} />
                  </span>
                ) : (
                  <Scene bg={bg} photo={isCustom ? photo : undefined} />
                )}
                <span className="pm-bg-tile-label">{uploading && isCustom ? 'Uploading…' : BG_NAMES[bg]}</span>
              </button>
            );
          })}
        </div>
        <input ref={file} type="file" accept="image/png,image/jpeg,image/webp" hidden onChange={(e) => upload(e.target.files?.[0])} />
      </div>

      <RowGroup footer="Your photo is resized on the server and only shown to you.">
        <ListRow icon={<IconPhotoPlus size={18} stroke={1.75} />} title={photo ? 'Choose another photo' : 'Use your own photo'} onClick={() => file.current?.click()} />
        {photo && <ListRow icon={<IconTrash size={18} stroke={1.75} />} title="Remove photo" danger chevron={false} onClick={removePhoto} />}
      </RowGroup>
        </>
      )}


      <RowGroup
        title="Sender pictures"
        footer="Looks up Gravatar, Libravatar and company icons through your PeltyMail server, so senders never see your IP. Your own pictures always show."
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
