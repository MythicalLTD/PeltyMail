import { useState } from 'react';
import { Anchor, Button, Divider, PasswordInput, Stack, Text, TextInput, Title } from '@mantine/core';
import { useForm } from '@mantine/form';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconFingerprint } from '@tabler/icons-react';
import { api, type Me } from '../lib/api';
import { friendlyPasskeyError, loginWithPasskey, passkeysSupported } from '../lib/webauthn';
import { Logo } from '../components/ui';
import { LoginProviderButtons, OAuthResult } from '../components/OAuth';
import { useOAuthProviders } from '../hooks/data';
import { keys, useStatus } from '../hooks/data';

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

export function LoginPage() {
  const { data: status } = useStatus();
  const { data: providers } = useOAuthProviders();
  const hasSso = !!providers?.login.length;
  const signedIn = useSignedIn();
  const [loading, setLoading] = useState(false);
  const [pkLoading, setPkLoading] = useState(false);
  const [mode, setMode] = useState<'login' | 'register'>('login');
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
      signedIn(await api.post<Me>(mode === 'login' ? '/auth/login' : '/auth/register', v));
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setLoading(false);
    }
  });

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

  return (
    <Shell>
      <OAuthResult />
      <div>
        <Title order={1} fz={40} lh="44px" style={{ letterSpacing: '-0.035em' }}>
          {mode === 'login' ? 'Welcome back' : 'Create account'}
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          {mode === 'login' ? 'Sign in to PeltyMail.' : 'Every address, one inbox, every device.'}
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
          <Stack gap={12}>
            {mode === 'register' && <TextInput placeholder="Name" aria-label="Name" autoComplete="name" {...form.getInputProps('name')} />}
            <TextInput
              placeholder="Email"
              aria-label="Email"
              autoComplete="username webauthn"
              inputMode="email"
              autoCapitalize="none"
              {...form.getInputProps('email')}
            />
            <PasswordInput
              placeholder="Password"
              aria-label="Password"
              autoComplete={mode === 'login' ? 'current-password' : 'new-password'}
              {...form.getInputProps('password')}
            />
            <Button type="submit" size="lg" h={56} fullWidth loading={loading} variant={mode === 'login' && (passkeysSupported() || hasSso) ? 'default' : 'filled'} mt={4}>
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
          Welcome to PeltyMail
        </Title>
        <Text fz={15} c="dimmed" mt={8}>
          First, create the login you'll use to open PeltyMail. Next you'll connect your email. Takes about two minutes.
        </Text>
      </div>
      <form onSubmit={submit}>
        <Stack gap={16}>
          <TextInput label="Your name" placeholder="Alex Smith" autoComplete="name" size="md" {...form.getInputProps('name')} />
          <TextInput
            label="Email"
            description="You'll sign in to PeltyMail with this."
            placeholder="you@example.com"
            autoComplete="username"
            inputMode="email"
            autoCapitalize="none"
            size="md"
            {...form.getInputProps('email')}
          />
          <PasswordInput
            label="Choose a password"
            description="At least 8 characters. This is a new password just for PeltyMail, not your email password."
            autoComplete="new-password"
            size="md"
            {...form.getInputProps('password')}
          />
          <Button type="submit" size="lg" h={56} fullWidth loading={loading} mt={8}>
            Create my login
          </Button>
          <Text fz={13} c="dimmed" ta="center">
            You're the admin of this server. You can invite others and add a passkey later in Settings.
          </Text>
        </Stack>
      </form>
    </Shell>
  );
}
