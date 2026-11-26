import { useState } from 'react';
import { Button, Stack, Text, TextInput } from '@mantine/core';
import { IconClock } from '@tabler/icons-react';
import { ListRow, Sheet } from './ui';
import { whenLabel } from './Compose';

const pad = (n: number) => String(n).padStart(2, '0');
const toLocalInput = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

export function snoozePresets(now = new Date()) {
  const at = (days: number, h: number) => {
    const d = new Date(now);
    d.setDate(d.getDate() + days);
    d.setHours(h, 0, 0, 0);
    return d;
  };
  const list: { label: string; date: Date }[] = [];
  if (now.getHours() < 15) list.push({ label: 'Later today', date: at(0, 18) });
  else list.push({ label: 'In 3 hours', date: new Date(now.getTime() + 3 * 3600_000) });
  list.push({ label: 'Tomorrow', date: at(1, 8) });
  const toSat = (6 - now.getDay() + 7) % 7 || 7;
  if (now.getDay() >= 1 && now.getDay() <= 4) list.push({ label: 'This weekend', date: at(toSat, 9) });
  const toMon = (8 - now.getDay()) % 7 || 7;
  list.push({ label: 'Next week', date: at(toMon, 8) });
  return list;
}

export function SnoozeSheet({ opened, onClose, onPick }: { opened: boolean; onClose: () => void; onPick: (d: Date) => void }) {
  const [custom, setCustom] = useState(false);
  const [value, setValue] = useState(() => toLocalInput(new Date(Date.now() + 24 * 3600_000)));
  return (
    <Sheet opened={opened} onClose={onClose} title="Snooze until" size="auto" width={440}>
      {custom ? (
        <Stack>
          <TextInput type="datetime-local" label="Date and time" value={value} onChange={(e) => setValue(e.currentTarget.value)} min={toLocalInput(new Date())} />
          <Button size="lg" fullWidth leftSection={<IconClock size={18} />} onClick={() => onPick(new Date(value))}>
            Snooze
          </Button>
        </Stack>
      ) : (
        <Stack gap={12}>
          <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
            {snoozePresets().map((p) => (
              <ListRow key={p.label} title={p.label} chevron={false} right={<Text fz={13} c="dimmed">{whenLabel(p.date)}</Text>} onClick={() => onPick(p.date)} />
            ))}
            <ListRow title="Pick date & time…" onClick={() => setCustom(true)} />
          </div>
          <Text fz={13} c="dimmed" px={4}>
            The message leaves your inbox and comes back, unread and with a notification, at that time.
          </Text>
        </Stack>
      )}
    </Sheet>
  );
}
