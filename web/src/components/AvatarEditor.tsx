import { useRef, useState } from 'react';
import { Button, Group, Loader, Stack, Text } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { IconCamera, IconPhoto, IconTrash } from '@tabler/icons-react';
import { api } from '../lib/api';
import { bumpAvatars } from '../lib/avatars';

/** Round picture with a camera badge; click to upload. `path` is the API endpoint (PUT/DELETE). */
export function AvatarEditor({
  path,
  version,
  fallback,
  size = 72,
  compact,
  onChange,
}: {
  path: string;
  version: number | null | undefined;
  fallback: string;
  size?: number;
  compact?: boolean;
  onChange: (v: number | null) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);

  const upload = async (f: File | undefined) => {
    if (!f) return;
    setBusy(true);
    try {
      const r = await api.upload<{ avatar: number }>(path, f);
      onChange(r.avatar);
      bumpAvatars();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
      if (input.current) input.current.value = '';
    }
  };

  const remove = async () => {
    setBusy(true);
    try {
      await api.del(path);
      onChange(null);
      bumpAvatars();
    } finally {
      setBusy(false);
    }
  };

  return (
    <Group gap={16} wrap="nowrap" style={compact ? { display: 'contents' } : undefined}>
      <button type="button" className="pm-avatar-edit pm-press" onClick={() => input.current?.click()} aria-label="Change picture">
        <span className="pm-avatar pm-avatar-self" data-img={version ? 'true' : undefined} style={{ width: size, height: size, fontSize: size * 0.38 }}>
          <span className="pm-avatar-text">{fallback}</span>
          {version ? <img src={`/api${path}?v=${version}`} alt="" draggable={false} /> : null}
        </span>
        <span className="pm-avatar-edit-badge">{busy ? <Loader size={12} color="var(--pm-on-accent)" /> : <IconCamera size={15} stroke={2} />}</span>
      </button>
      {!compact && <Stack gap={6}>
        <Text fz={13} c="dimmed">
          PNG, JPEG, WebP or GIF. Cropped to a circle.
        </Text>
        <Group gap={8}>
          <Button size="xs" variant="default" leftSection={<IconPhoto size={14} />} onClick={() => input.current?.click()}>
            {version ? 'Change' : 'Upload'}
          </Button>
          {version ? (
            <Button size="xs" variant="subtle" color="gray" leftSection={<IconTrash size={14} />} onClick={remove}>
              Remove
            </Button>
          ) : null}
        </Group>
      </Stack>}
      <input ref={input} type="file" accept="image/png,image/jpeg,image/webp,image/gif" hidden onChange={(e) => upload(e.target.files?.[0])} />
    </Group>
  );
}
