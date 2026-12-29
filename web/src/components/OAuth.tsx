import { useEffect } from 'react';
import { Button, Stack } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconBrandGithub, IconBrandGoogle, IconBrandWindows, IconCheck, IconKey } from '@tabler/icons-react';
import { useLocation, useNavigate } from 'react-router';
import { api, oauthStart } from '../lib/api';
import { isDesktopApp } from '../lib/desktop';
import { keys, useOAuthProviders } from '../hooks/data';

export const PROVIDER_NAMES: Record<string, string> = {
  google: 'Google',
  microsoft: 'Microsoft',
  github: 'GitHub',
  oidc: 'SSO',
  password: 'IMAP',
  jmap: 'JMAP',
    ews: 'Exchange (EWS)',
};

export function ProviderIcon({ id, size = 20 }: { id: string; size?: number }) {
  switch (id) {
    case 'google':
      return <IconBrandGoogle size={size} stroke={1.75} />;
    case 'microsoft':
      return <IconBrandWindows size={size} stroke={1.75} />;
    case 'github':
      return <IconBrandGithub size={size} stroke={1.75} />;
    default:
      return <IconKey size={size} stroke={1.75} />;
  }
}

/** Connects a mailbox. The desktop app signs in through the normal browser and comes back by itself. */
function link(provider: string, returnTo?: string) {
  if (!isDesktopApp) return oauthStart(provider, 'link', returnTo);
  const q = new URLSearchParams({ purpose: 'link', ...(returnTo ? { return: returnTo } : {}) });
  api
    .get(`/oauth/${provider}/start?${q}`)
    .then(() => notifications.show({ message: 'Continue in your browser', autoClose: 8000 }))
    .catch((e: Error) => notifications.show({ title: 'Not connected', message: e.message }));
}

/** "Continue with Google / Microsoft" for connecting a mailbox. Renders nothing if none is configured. */
export function LinkMailboxButtons({ returnTo }: { returnTo?: string }) {
  const { data } = useOAuthProviders();
  if (!data?.link.length) return null;
  return (
    <Stack gap={10}>
      {data.link.map((p) => (
        <Button key={p} size="lg" h={56} fullWidth leftSection={<ProviderIcon id={p} size={22} />} onClick={() => link(p, returnTo)}>
          Continue with {p === 'google' ? 'Gmail' : 'Outlook'}
        </Button>
      ))}
    </Stack>
  );
}

/** Single sign-on buttons on the login screen. */
export function LoginProviderButtons() {
  const location = useLocation();
  const { data } = useOAuthProviders();
  if (!data?.login.length) return null;
  return (
    <Stack gap={10}>
      {data.login.map((p) => (
        <Button key={p.id} variant="default" size="lg" h={56} fullWidth leftSection={<ProviderIcon id={p.id} size={22} />} onClick={() => oauthStart(p.id, 'login', location.pathname === '/connect-app' ? location.pathname + location.search : undefined)}>
          Continue with {p.name}
        </Button>
      ))}
    </Stack>
  );
}

/** Shows the result of an OAuth round-trip (?oauth_error, ?linked, ?connected) and cleans the URL. */
export function OAuthResult({ onLinked }: { onLinked?: (accountId: number) => void }) {
  const location = useLocation();
  const navigate = useNavigate();
  const qc = useQueryClient();
  useEffect(() => {
    const q = new URLSearchParams(location.search);
    const error = q.get('oauth_error');
    const linked = q.get('linked');
    const connected = q.get('connected');
    if (!error && !linked && !connected) return;
    if (error) notifications.show({ title: 'Not connected', message: error, autoClose: 10000 });
    if (linked) {
      notifications.show({ icon: <IconCheck size={16} />, message: 'Mailbox connected' });
      qc.invalidateQueries({ queryKey: keys.accounts });
      qc.invalidateQueries({ queryKey: keys.identities });
      onLinked?.(Number(linked));
    }
    if (connected) {
      notifications.show({ icon: <IconCheck size={16} />, message: `${PROVIDER_NAMES[connected] ?? connected} sign-in connected` });
      qc.invalidateQueries({ queryKey: ['logins'] });
    }
    ['oauth_error', 'linked', 'connected'].forEach((k) => q.delete(k));
    if (linked && location.pathname === '/welcome') {
      q.set('step', '1');
      q.set('account', linked);
    }
    navigate({ pathname: location.pathname, search: q.toString() }, { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location.search]);
  return null;
}
