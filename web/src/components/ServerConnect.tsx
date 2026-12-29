import { useState } from 'react';
import { Button, Stack, Text, TextInput } from '@mantine/core';
import { IconCloudOff, IconLogin2 } from '@tabler/icons-react';
import { notifications } from '@mantine/notifications';
import { appServer, connectServer, disconnectServer } from '../lib/desktop';
import { EmptyState } from './ui';

/** Desktop app: asks for the address of a PeltyMail server and signs in through the browser. */
export function ServerForm() {
  const [url, setUrl] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [waiting, setWaiting] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!url.trim()) return setError('Enter the address you open PeltyMail at');
    setError('');
    setBusy(true);
    try {
      await connectServer(url);
      setWaiting(true);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit}>
      <Stack>
        <TextInput
          label="Server address"
          placeholder="mail.example.com"
          size="md"
          value={url}
          onChange={(e) => {
            setUrl(e.currentTarget.value);
            setWaiting(false);
          }}
          error={error || undefined}
          inputMode="url"
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
          data-autofocus
        />
        <Text fz={13} c="dimmed">
          Mailboxes you added on this computer stay here and keep working.
        </Text>
        {waiting && (
          <Text fz={14} role="status">
            Continue in your browser. PeltyMail opens your mail when you are done there.
          </Text>
        )}
        <Button type="submit" size="lg" fullWidth loading={busy}>
          {waiting ? 'Open the browser again' : 'Continue in the browser'}
        </Button>
      </Stack>
    </form>
  );
}

/** Desktop app connected to a server that signed it out or does not answer. */
export function ServerProblem({ signedOut }: { signedOut: boolean }) {
  const [busy, setBusy] = useState(false);
  const run = (job: () => Promise<unknown>) => async () => {
    setBusy(true);
    try {
      await job();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };
  const host = appServer?.replace(/^https?:\/\//, '');
  return (
    <EmptyState
      icon={signedOut ? <IconLogin2 size={26} stroke={1.5} /> : <IconCloudOff size={26} stroke={1.5} />}
      title={signedOut ? 'You were signed out' : `Cannot reach ${host}`}
      text={signedOut ? `Sign in to ${host} again to see your mail.` : 'Check your connection, or try again in a moment.'}
      action={
        <Stack gap={10} mt="md">
          {signedOut ? (
            <Button loading={busy} onClick={run(() => connectServer(appServer!))}>
              Sign in again
            </Button>
          ) : (
            <Button onClick={() => window.location.reload()}>Try again</Button>
          )}
          <Button variant="default" disabled={busy} onClick={run(disconnectServer)}>
            Use PeltyMail without a server
          </Button>
        </Stack>
      }
    />
  );
}
