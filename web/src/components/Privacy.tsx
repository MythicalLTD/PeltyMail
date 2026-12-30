import { useMemo } from 'react';
import { Group, Popover, Stack, Text } from '@mantine/core';
import { IconShieldLock } from '@tabler/icons-react';
import { usePrefs } from '../hooks/data';
import type { Detail } from '../lib/api';
import { cleanText, protect, type Protected } from '../lib/privacy';

/** On until switched off, also before the settings have arrived. */
export function usePrivacy() {
  const { data } = usePrefs();
  return { block: data?.block_trackers !== false, clean: data?.clean_links !== false };
}

/** A mail without what tells the sender about its reader. */
export function useProtected(m: Detail | undefined): { mail: Detail | undefined; found: Protected | null } {
  const { block, clean } = usePrivacy();
  return useMemo(() => {
    if (!m) return { mail: m, found: null };
    const found = m.html ? protect(m.html, { block, clean }) : null;
    return { mail: { ...m, html: found ? found.html : m.html, text: m.text && clean ? cleanText(m.text) : m.text }, found };
  }, [m, block, clean]);
}

const many = (n: number, what: string) => `${n} ${what}${n === 1 ? '' : 's'}`;

export function PrivacyBanner({ found, remote, onShow }: { found: Protected; remote: boolean; onShow: () => void }) {
  const waiting = remote ? 0 : found.images;
  const parts = [
    found.pixels > 0 && `${many(found.pixels, 'tracker')} blocked`,
    waiting > 0 && `${many(waiting, 'remote image')} ${found.pixels ? 'not loaded' : 'blocked'}`,
  ].filter(Boolean);
  if (!parts.length) return null;
  return (
    <Group justify="space-between" gap="4px 12px" className="pm-reader-banner">
      <Group gap={10} wrap="nowrap">
        <IconShieldLock size={18} stroke={1.6} color="var(--pm-text-3)" style={{ flexShrink: 0 }} />
        <Text fz={13} c="dimmed">{parts.join(', ')}</Text>
      </Group>
      <Group gap={14} wrap="nowrap">
        {found.pixels > 0 && (
          <Popover width={300} position="bottom-end" shadow="md">
            <Popover.Target>
              <button type="button" className="pm-reader-details">See who</button>
            </Popover.Target>
            <Popover.Dropdown>
              <Stack gap={8}>
                <Text fz={13} fw={600}>Would have been told that you opened this</Text>
                {found.trackers.map((t) => (
                  <div key={t.name}>
                    <Text fz={13}>{t.name}</Text>
                    {t.name !== t.host && <Text fz={12} c="dimmed" style={{ overflowWrap: 'anywhere' }}>{t.host}</Text>}
                  </div>
                ))}
                {found.cleaned > 0 && <Text fz={12} c="dimmed">{many(found.cleaned, 'link')} cleaned of tracking labels.</Text>}
                {found.counted > 0 && <Text fz={12} c="dimmed">{many(found.counted, 'link')} still {found.counted === 1 ? 'goes' : 'go'} through the sender’s counter, because only it knows where {found.counted === 1 ? 'it leads' : 'they lead'}.</Text>}
                {found.images > 0 && <Text fz={12} c="dimmed">Loading the other images shows their servers your IP address.</Text>}
              </Stack>
            </Popover.Dropdown>
          </Popover>
        )}
        {waiting > 0 && <button type="button" className="pm-reader-details" onClick={onShow}>{found.pixels ? 'Show images' : 'Show'}</button>}
      </Group>
    </Group>
  );
}
