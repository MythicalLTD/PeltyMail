import { useEffect, useState } from 'react';
import { Anchor, Box, Button, Divider, PasswordInput, Stack, Text, TextInput, Title } from '@mantine/core';
import { useForm } from '@mantine/form';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { IconFingerprint, IconKey } from '@tabler/icons-react';
import { useNavigate, useParams } from 'react-router';
import QRCode from 'qrcode';
import { api, type LoginNeeds2fa, type Me } from '../lib/api';
import { friendlyPasskeyError, loginWithPasskey, passkeysSupported, registerPasskey } from '../lib/webauthn';
import { Logo } from '../components/Logo';
import { Sheet } from '../components/ui';
import { LoginProviderButtons, OAuthResult } from '../components/OAuth';
import { useMe, useOAuthProviders } from '../hooks/data';
import { keys, useStatus } from '../hooks/data';
import { useAppName } from '../lib/brand';
import { markServingCache } from '../lib/offline';

function Shell({ children }: { children: React.ReactNode }) {
  return (
    <div className="pm-auth">
      <Stack w="100%" maw={400} gap={32} className="pm-rise">
        <Logo size={40} withText={false} />
        {children}
      </Stack>
    </div>
  );
}

function useSignedIn() {
  const qc = useQueryClient();
  return (me: Me) => {
    qc.setQueryData(keys.me, me);
    qc.invalidateQueries({ queryKey: keys.status });
  };
}

function isNeeds2fa(v: unknown): v is LoginNeeds2fa {
  return !!v && typeof v === 'object' && (v as LoginNeeds2fa).needs_2fa === true && typeof (v as LoginNeeds2fa).ceremony === 'string';
}

export function LoginPage() {
  const appName = useAppName();
  const { data: status } = useStatus();
  const { data: providers } = useOAuthProviders();
  const hasSso = !!providers?.login.length;
  const signedIn = useSignedIn();
  const [loading, setLoading] = useState(false);
  const [pkLoading, setPkLoading] = useState(false);
  const [mode, setMode] = useState<'login' | 'register'>('login');
  const [twofa, setTwofa] = useState<{ ceremony: string; code: string } | null>(null);
  const form = useForm({
    initialValues: { name: '', email: '', password: '' },
    validate: {
      email: (v) => (/^\S+@\S+\.\S+$/.test(v) ? null : 'Enter a valid email'),
      password: (v) => (v.length >= (mode === 'register' ? 8 : 1) ? null : mode === 'register' ? 'At least 8 characters' : 'Enter your password'),
      name: (v) => (mode === 'register' && !v.trim() ? 'Enter your name' : null),
    },
  });

  const submit = form.onSubmit(async (v) => {
    setLoading(true);
    try {
      if (mode === 'register') {
        signedIn(await api.post<Me>('/auth/register', v));
        return;
      }
      const res = await api.post<Me | LoginNeeds2fa>('/auth/login', v);
      if (isNeeds2fa(res)) {
        setTwofa({ ceremony: res.ceremony, code: '' });
        return;
      }
      signedIn(res);
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setLoading(false);
    }
  });

  const verify2fa = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!twofa) return;
    setLoading(true);
    try {
      signedIn(await api.post<Me>('/auth/2fa/verify', { ceremony: twofa.ceremony, code: twofa.code }));
      setTwofa(null);
    } catch (err) {
      notifications.show({ message: (err as Error).message });
    } finally {
      setLoading(false);
    }
  };

  const passkey = async () => {
    setPkLoading(true);
    try {
      signedIn(await loginWithPasskey());
    } catch (e) {
      notifications.show({ title: 'Passkey sign-in failed', message: friendlyPasskeyError(e) });
    } finally {
      setPkLoading(false);
    }
  };

  if (twofa) {
    return (
      <Shell>
        <div>
          <Title order={1} fz={40} lh="44px" style={{ letterSpacing: '-0.035em' }}>
            Check your authenticator
          </Title>
          <Text fz={15} c="dimmed" mt={8}>
            Enter the 6-digit code from your app, or a backup code.
          </Text>
        </div>
        <form onSubmit={verify2fa}>
          <Stack gap={16}>
            <TextInput
              placeholder="123456"
              aria-label="Authentication code"
              size="md"
              autoComplete="one-time-code"
              inputMode="numeric"
              autoFocus
              value={twofa.code}
              onChange={(e) => setTwofa({ ...twofa, code: e.currentTarget.value })}
            />
            <Button type="submit" size="lg" h={56} fullWidth loading={loading} disabled={twofa.code.trim().length < 6}>
              Continue
            </Button>
            <Anchor component="button" type="button" c="dimmed" fz={14} onClick={() => setTwofa(null)}>
              Back to sign in
            </Anchor>
          </Stack>
        </form>
      </Shell>
    );
  }

  return (
    <Shell>
      <OAuthResult />
      <div>
        <Title order={1} fz={40} lh="44px" style={{ letterSpacing: '-0.035em' }}>
          {mode === 'login' ? 'Welcome back' : 'Create account'}
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          {mode === 'login' ? `Sign in to ${appName}.` : 'Every address, one inbox, every device.'}
        </Text>
      </div>

      <Stack gap={16}>
        {mode === 'login' && (passkeysSupported() || hasSso) && (
          <>
            {passkeysSupported() && (
              <Button size="lg" h={56} fullWidth leftSection={<IconFingerprint size={22} />} loading={pkLoading} onClick={passkey}>
                Sign in with passkey
              </Button>
            )}
            <LoginProviderButtons />
            <Divider label="or use your password" labelPosition="center" color="var(--pm-border)" />
          </>
        )}

        <form onSubmit={submit}>
          <Stack gap={16}>
            {mode === 'register' && <TextInput placeholder="Name" aria-label="Name" size="md" autoComplete="name" {...form.getInputProps('name')} />}
            <TextInput
              placeholder="Email"
              aria-label="Email"
              size="md"
              autoComplete="username webauthn"
              inputMode="email"
              autoCapitalize="none"
              {...form.getInputProps('email')}
            />
            <PasswordInput
              placeholder="Password"
              aria-label="Password"
              size="md"
              autoComplete={mode === 'login' ? 'current-password' : 'new-password'}
              {...form.getInputProps('password')}
            />
            <Button type="submit" size="lg" h={56} fullWidth loading={loading} mt={4}>
              {mode === 'login' ? 'Sign in' : 'Create account'}
            </Button>
          </Stack>
        </form>
      </Stack>

      {status?.allow_registration && (
        <Text fz={15} c="dimmed">
          {mode === 'login' ? 'New here? ' : 'Have an account? '}
          <Anchor component="button" type="button" c="var(--pm-text)" fw={600} onClick={() => setMode(mode === 'login' ? 'register' : 'login')}>
            {mode === 'login' ? 'Create an account' : 'Sign in'}
          </Anchor>
        </Text>
      )}
    </Shell>
  );
}

export function SetupPage() {
  const appName = useAppName();
  const signedIn = useSignedIn();
  const [loading, setLoading] = useState(false);
  const form = useForm({
    initialValues: { name: '', email: '', password: '' },
    validate: {
      name: (v) => (v.trim() ? null : 'Enter your name'),
      email: (v) => (/^\S+@\S+\.\S+$/.test(v) ? null : 'Enter a valid email'),
      password: (v) => (v.length >= 8 ? null : 'Use at least 8 characters'),
    },
  });

  const submit = form.onSubmit(async ({ name, email, password }) => {
    setLoading(true);
    try {
      signedIn(await api.post<Me>('/setup', { name, email, password }));
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setLoading(false);
    }
  });

  return (
    <Shell>
      <div>
        <Title order={1} fz={40} lh="44px" style={{ letterSpacing: '-0.035em' }}>
          Welcome to {appName}
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          First, create the login you'll use to open {appName}. Next you'll connect your email. Takes about two minutes.
        </Text>
      </div>
      <form onSubmit={submit}>
        <Stack gap={16}>
          <TextInput label="Your name" placeholder="Alex Smith" autoComplete="name" size="md" {...form.getInputProps('name')} />
          <TextInput
            label="Email"
            description={`You'll sign in to ${appName} with this.`}
            placeholder="you@example.com"
            autoComplete="username"
            inputMode="email"
            autoCapitalize="none"
            size="md"
            {...form.getInputProps('email')}
          />
          <PasswordInput
            label="Choose a password"
            description={`At least 8 characters. This is a new password just for ${appName}, not your email password.`}
            autoComplete="new-password"
            size="md"
            {...form.getInputProps('password')}
          />
          <Button type="submit" size="lg" h={56} fullWidth loading={loading} mt={8}>
            Create my login
          </Button>
          <Text fz={13} c="dimmed" ta="center">
            You're the admin of this server. You can add people later from Admin, and a passkey from Settings.
          </Text>
        </Stack>
      </form>
    </Shell>
  );
}

export function InviteAcceptPage() {
  const { token = '' } = useParams();
  const appName = useAppName();
  const signedIn = useSignedIn();
  const [loading, setLoading] = useState(false);
  const preview = useQuery({
    queryKey: ['invite', token],
    queryFn: () => api.get<{ email: string; name: string; open?: boolean; app_name: string }>(`/auth/invite/${token}`),
    enabled: !!token,
    retry: false,
  });
  const open = !!preview.data?.open || preview.data?.email === '';
  const form = useForm({
    initialValues: { name: '', email: '', password: '' },
    validate: {
      password: (v) => (v.length >= 8 ? null : 'Use at least 8 characters'),
      email: (v) => (!open || /^\S+@\S+\.\S+$/.test(v) ? null : 'Enter a valid email'),
    },
  });

  useEffect(() => {
    if (preview.data?.name) form.setFieldValue('name', preview.data.name);
    if (preview.data?.email) form.setFieldValue('email', preview.data.email);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [preview.data?.name, preview.data?.email]);

  const submit = form.onSubmit(async ({ name, email, password }) => {
    setLoading(true);
    try {
      signedIn(await api.post<Me>(`/auth/invite/${token}/accept`, { name, password, email: open ? email : undefined }));
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setLoading(false);
    }
  });

  if (preview.isError) {
    return (
      <Shell>
        <Title order={1} fz={32} style={{ letterSpacing: '-0.03em' }}>
          Invite unavailable
        </Title>
        <Text c="dimmed">{(preview.error as Error).message || 'This invite link is invalid or expired.'}</Text>
      </Shell>
    );
  }

  return (
    <Shell>
      <div>
        <Title order={1} fz={36} lh="40px" style={{ letterSpacing: '-0.035em' }}>
          Join {preview.data?.app_name || appName}
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          {open
            ? 'Create your login, then connect the mailbox you want to read here.'
            : `Create your login for ${preview.data?.email || '…'}. Next you'll bring the email address you want to read here.`}
        </Text>
      </div>
      <form onSubmit={submit}>
        <Stack gap={16}>
          <TextInput label="Your name" autoComplete="name" size="md" {...form.getInputProps('name')} />
          {open && (
            <TextInput
              label="Login email"
              description={`You'll sign into ${preview.data?.app_name || appName} with this.`}
              inputMode="email"
              autoCapitalize="none"
              autoComplete="username"
              size="md"
              {...form.getInputProps('email')}
            />
          )}
          <PasswordInput label="Choose a password" description="At least 8 characters" autoComplete="new-password" size="md" {...form.getInputProps('password')} />
          <Button type="submit" size="lg" h={56} fullWidth loading={loading || preview.isLoading}>
            Create my login
          </Button>
        </Stack>
      </form>
    </Shell>
  );
}

export function VerifyEmailPage() {
  const { token = '' } = useParams();
  const signedIn = useSignedIn();
  const navigate = useNavigate();
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const me = await api.post<Me>(`/auth/verify/${token}`);
        if (cancelled) return;
        signedIn(me);
        navigate('/', { replace: true });
      } catch (e) {
        if (!cancelled) setError((e as Error).message);
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [token]);

  return (
    <Shell>
      <Title order={1} fz={32} style={{ letterSpacing: '-0.03em' }}>
        {error ? 'Could not verify' : 'Verifying…'}
      </Title>
      <Text c="dimmed">{error || 'Confirming your email.'}</Text>
    </Shell>
  );
}

export function VerifyGate({ children }: { children: React.ReactNode }) {
  const { data: me } = useMe();
  const appName = useAppName();
  const [busy, setBusy] = useState(false);
  if (!me || me.email_verified !== false) return children;

  return (
    <Shell>
      <div>
        <Title order={1} fz={32} style={{ letterSpacing: '-0.03em' }}>
          Verify your email
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          We sent a link to {me.email}. Open it to finish setting up {appName}, then connect the mailbox you want to read here.
        </Text>
      </div>
      <Button
        size="lg"
        h={56}
        fullWidth
        loading={busy}
        onClick={async () => {
          setBusy(true);
          try {
            await api.post('/auth/verify/resend');
            notifications.show({ message: 'Verification email sent' });
          } catch (e) {
            notifications.show({ message: (e as Error).message });
          } finally {
            setBusy(false);
          }
        }}
      >
        Resend verification email
      </Button>
    </Shell>
  );
}

/** Blocks the mail app until the server-required 2FA / passkey is set up. */
export function TwoFaRequiredGate({ children }: { children: React.ReactNode }) {
  const { data: me } = useMe();
  const appName = useAppName();
  const qc = useQueryClient();
  const [busy2fa, setBusy2fa] = useState(false);
  const [adding, setAdding] = useState(false);
  const [totpSetup, setTotpSetup] = useState<{ ceremony: string; secret: string; otpauth_url: string; qr: string; code: string } | null>(null);
  const [backupCodes, setBackupCodes] = useState<string[] | null>(null);

  useEffect(() => {
    if (me?.requires_2fa_setup) markServingCache(false);
  }, [me?.requires_2fa_setup]);

  if (!me?.requires_2fa_setup) return children;

  const startTotp = async () => {
    setBusy2fa(true);
    try {
      const r = await api.post<{ ceremony: string; secret: string; otpauth_url: string }>('/auth/2fa/setup/start');
      const qr = await QRCode.toDataURL(r.otpauth_url, { width: 200, margin: 2 });
      setTotpSetup({ ...r, qr, code: '' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const confirmTotp = async () => {
    if (!totpSetup) return;
    setBusy2fa(true);
    try {
      const r = await api.post<{ backup_codes: string[]; me: Me }>('/auth/2fa/setup/confirm', {
        ceremony: totpSetup.ceremony,
        code: totpSetup.code,
      });
      qc.setQueryData(keys.me, r.me);
      setBackupCodes(r.backup_codes);
      setTotpSetup(null);
      notifications.show({ message: 'Two-factor authentication enabled' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const addPasskey = async () => {
    setAdding(true);
    try {
      await registerPasskey();
      const next = await api.get<Me>('/auth/me');
      qc.setQueryData(keys.me, next);
      notifications.show({ icon: <IconFingerprint size={16} />, message: 'Passkey added' });
    } catch (e) {
      notifications.show({ title: 'Passkey not added', message: friendlyPasskeyError(e) });
    } finally {
      setAdding(false);
    }
  };

  const logout = async () => {
    await api.post('/auth/logout').catch(() => {});
    const { clearOffline } = await import('../lib/offline');
    await clearOffline().catch(() => {});
    qc.clear();
    window.location.replace('/');
  };

  return (
    <>
      <Shell>
        <div>
          <Title order={1} fz={32} style={{ letterSpacing: '-0.03em' }}>
            Security required
          </Title>
          <Text fz={15} c="dimmed" mt={8}>
            {appName} needs two-factor authentication or a passkey before you can use mail on this server.
          </Text>
        </div>
      </Shell>

      <Sheet
        opened={!totpSetup && !backupCodes}
        onClose={() => {}}
        title="Set up 2FA or a passkey"
        closeOnClickOutside={false}
        closeOnEscape={false}
        withCloseButton={false}
      >
        <Stack gap="md">
          <Text fz={15} c="dimmed">
            This server requires two-factor authentication or a passkey before you can use mail.
          </Text>
          <Button size="lg" fullWidth leftSection={<IconKey size={18} />} loading={busy2fa} onClick={startTotp}>
            Turn on authenticator app
          </Button>
          {passkeysSupported() && (
            <Button size="lg" fullWidth variant="default" leftSection={<IconFingerprint size={18} />} loading={adding} onClick={addPasskey}>
              Add a passkey
            </Button>
          )}
          <Button size="lg" fullWidth variant="subtle" color="gray" onClick={logout}>
            Sign out
          </Button>
        </Stack>
      </Sheet>

      <Sheet opened={!!totpSetup} onClose={() => setTotpSetup(null)} title="Set up authenticator" closeOnClickOutside={false}>
        {totpSetup && (
          <Stack>
            <Text size="sm" c="dimmed">
              Scan this with your authenticator app, or enter the key manually.
            </Text>
            <Box ta="center">
              <img src={totpSetup.qr} alt="Authenticator QR code" width={200} height={200} style={{ borderRadius: 12 }} />
            </Box>
            <TextInput label="Secret key" value={totpSetup.secret} readOnly onFocus={(e) => e.currentTarget.select()} />
            <TextInput
              label="Verification code"
              placeholder="123456"
              autoComplete="one-time-code"
              inputMode="numeric"
              value={totpSetup.code}
              onChange={(e) => setTotpSetup({ ...totpSetup, code: e.currentTarget.value })}
            />
            <Button size="lg" fullWidth loading={busy2fa} disabled={totpSetup.code.trim().length < 6} onClick={confirmTotp}>
              Enable 2FA
            </Button>
          </Stack>
        )}
      </Sheet>

      <Sheet opened={!!backupCodes} onClose={() => setBackupCodes(null)} title="Backup codes" closeOnClickOutside={false} withCloseButton={false} closeOnEscape={false}>
        {backupCodes && (
          <Stack>
            <Text size="sm" c="dimmed">
              Save these somewhere safe. Each code works once if you lose your authenticator.
            </Text>
            <Box
              p={12}
              style={{
                fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
                fontSize: 15,
                lineHeight: 1.7,
                background: 'var(--pm-fill)',
                borderRadius: 12,
              }}
            >
              {backupCodes.map((c) => (
                <div key={c}>{c}</div>
              ))}
            </Box>
            <Button
              variant="default"
              onClick={async () => {
                await navigator.clipboard.writeText(backupCodes.join('\n'));
                notifications.show({ message: 'Copied' });
              }}
            >
              Copy codes
            </Button>
            <Button size="lg" fullWidth onClick={() => setBackupCodes(null)}>
              Done
            </Button>
          </Stack>
        )}
      </Sheet>
    </>
  );
}
