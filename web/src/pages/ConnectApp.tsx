import { useState } from 'react';
import { Button, Stack, Text, Title } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useSearchParams } from 'react-router';
import { Logo } from '../components/Logo';
import { useMe } from '../hooks/data';
import { api } from '../lib/api';
import { useAppName } from '../lib/brand';

/** In the browser: lets the desktop app on this computer into the account. */
export function ConnectAppPage() {
  const [q] = useSearchParams();
  const { data: me } = useMe();
  const appName = useAppName();
  const [busy, setBusy] = useState(false);
  const port = Number(q.get('port'));
  const state = q.get('state');
  const challenge = q.get('challenge');
  const valid = Number.isInteger(port) && port > 0 && port < 65536 && !!state && !!challenge;

  // only ever back to this computer
  const back = (code?: string) => {
    const p = new URLSearchParams({ state: state!, ...(code ? { code } : {}) });
    window.location.replace(`http://127.0.0.1:${port}/api/desktop/server/done?${p}`);
  };
  const allow = async () => {
    setBusy(true);
    try {
      back((await api.post<{ code: string }>('/auth/app', { challenge })).code);
    } catch (e) {
      notifications.show({ message: (e as Error).message });
      setBusy(false);
    }
  };

  return (
    <div className="pm-auth">
      <Stack w="100%" maw={400} gap={32} className="pm-rise">
        <Logo size={40} withText={false} />
        <div>
          <Title order={1} fz={32} lh="38px" style={{ letterSpacing: '-0.03em', textWrap: 'balance' }}>
            {valid ? 'Connect the desktop app?' : 'This link is not complete'}
          </Title>
          <Text fz={15} c="dimmed" mt={8}>
            {valid
              ? `The PeltyMail app on this computer gets full access to ${me?.email ?? 'your account'} on ${appName}. Continue only if you just asked for this in the app.`
              : 'Go back to the PeltyMail app and try again from there.'}
          </Text>
        </div>
        {valid && (
          <Stack gap={10}>
            <Button size="lg" h={56} fullWidth loading={busy} onClick={allow}>
              Connect
            </Button>
            <Button variant="default" size="lg" h={56} fullWidth disabled={busy} onClick={() => back()}>
              Cancel
            </Button>
            <Text fz={13} c="dimmed" ta="center">
              You can sign the app out later in Settings → Security.
            </Text>
          </Stack>
        )}
      </Stack>
    </div>
  );
}
