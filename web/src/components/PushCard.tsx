import { useEffect, useState } from 'react';
import { DISMISS, LOCAL, writeLocal } from '../lib/userPrefs';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { Button, Group, Stack, Text } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { IconBell, IconBellOff, IconShare2, IconSquarePlus, IconX } from '@tabler/icons-react';
import { useAppName } from '../lib/brand';
import { enablePush, getPushState, type PushState } from '../lib/push';

const SIDEBAR_DISMISS = LOCAL.pushSidebarDismissed;

export function usePushState() {
  const [state, setState] = useState<PushState | null>(null);
  const refresh = () => getPushState().then(setState).catch(() => setState('unsupported'));
  useEffect(() => {
    refresh();
  }, []);
  return { state, refresh };
}

function Step({ n, children }: { n: number; children: React.ReactNode }) {
  return (
    <Group gap={12} wrap="nowrap" align="flex-start">
      <span className="pm-mono" style={{ width: 22, height: 22, fontSize: 11 }}>
        {n}
      </span>
      <Text fz={13} c="dimmed" style={{ flex: 1 }}>
        {children}
      </Text>
    </Group>
  );
}

export function IosInstallSteps() {
  const appName = useAppName();
  return (
    <Stack gap={10}>
      <Step n={1}>Open {appName} in Safari.</Step>
      <Step n={2}>
        Tap <IconShare2 size={14} style={{ verticalAlign: -2 }} /> Share.
      </Step>
      <Step n={3}>
        Choose <IconSquarePlus size={14} style={{ verticalAlign: -2 }} /> Add to Home Screen and open it from there.
      </Step>
    </Stack>
  );
}

/** Card that turns on push notifications for this device. */
export function PushCard({ compact = false, onEnabled }: { compact?: boolean; onEnabled?: () => void }) {
  const appName = useAppName();
  const { state, refresh } = usePushState();
  const [loading, setLoading] = useState(false);
  const { data: prefs } = usePrefs();
  const savePrefs = useSavePrefs();
  const [localDismissed, setDismissed] = useState(() => {
    if (!compact) return false;
    try {
      return localStorage.getItem(SIDEBAR_DISMISS) === '1';
    } catch {
      return false;
    }
  });
  const dismissed = compact && (localDismissed || !!prefs?.dismissed?.includes(DISMISS.pushSidebar));

  if (state === null || state === 'on') return null;
  if (compact && (dismissed || state === 'unsupported' || state === 'insecure' || state === 'denied')) return null;

  const dismiss = () => {
    setDismissed(true);
    writeLocal(SIDEBAR_DISMISS, '1');
    const list = new Set(prefs?.dismissed ?? []);
    list.add(DISMISS.pushSidebar);
    void savePrefs({ dismissed: [...list] }).catch(() => {});
  };

  const enable = async () => {
    setLoading(true);
    try {
      await enablePush();
      notifications.show({ icon: <IconBell size={16} />, message: 'Notifications are on for this device' });
      if (compact) dismiss();
      onEnabled?.();
    } catch (e) {
      notifications.show({ title: 'Notifications not enabled', message: (e as Error).message });
    } finally {
      setLoading(false);
      refresh();
    }
  };

  const head = (icon: React.ReactNode, title: string, text?: string) => (
    <Group gap={12} wrap="nowrap" align="flex-start">
      <span className="pm-icontile" style={{ width: 36, height: 36, borderRadius: 999 }}>
        {icon}
      </span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Text fz={15} fw={600}>
          {title}
        </Text>
        {text && (
          <Text fz={13} c="dimmed">
            {text}
          </Text>
        )}
      </div>
      {compact && (
        <button type="button" className="pm-promo-close" onClick={dismiss} aria-label="Dismiss" title="Dismiss">
          <IconX size={16} stroke={1.75} />
        </button>
      )}
    </Group>
  );

  return (
    <div className="pm-card" style={{ padding: compact ? 14 : 20, position: 'relative' }}>
      <Stack gap={14}>
        {state === 'ios-needs-install' && (
          <>
            {head(<IconBell size={18} stroke={1.75} />, 'Notifications on iPhone', `Install ${appName} first:`)}
            <IosInstallSteps />
          </>
        )}
        {state === 'insecure' && head(<IconBellOff size={18} stroke={1.75} />, 'Notifications need HTTPS', `Put ${appName} behind a reverse proxy with a certificate.`)}
        {state === 'unsupported' && head(<IconBellOff size={18} stroke={1.75} />, 'Not supported here', 'This browser has no Web Push.')}
        {state === 'denied' && head(<IconBellOff size={18} stroke={1.75} />, 'Notifications are blocked', 'Allow them for this site in your browser or system settings.')}
        {state === 'off' && (
          <>
            {head(<IconBell size={18} stroke={1.75} />, 'Get notified', compact ? undefined : `New mail on this device, even when ${appName} is closed.`)}
            <Button fullWidth size={compact ? 'sm' : 'md'} loading={loading} onClick={enable}>
              Turn on
            </Button>
          </>
        )}
      </Stack>
    </div>
  );
}
