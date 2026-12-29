import { useEffect, useState } from 'react';
import { Box, Button, Group, Stack, Text, Title } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { IconBell } from '@tabler/icons-react';
import { useNavigate, useSearchParams } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { AccountForm } from '../components/AccountForm';
import { Logo } from '../components/Logo';
import { PinForm } from '../components/DesktopSettings';
import { ServerForm } from '../components/ServerConnect';
import { Sheet } from '../components/ui';
import { Welcome } from '../components/Welcome';
import { IosInstallSteps, usePushState } from '../components/PushCard';
import { keys, useAccounts, useMe } from '../hooks/data';
import { api } from '../lib/api';
import { useAppName } from '../lib/brand';
import { isDesktopApp, isLocalApp } from '../lib/desktop';
import { enablePush } from '../lib/push';

type StepId = 'hello' | 'mailbox' | 'domain' | 'notify' | 'pin';

// Mailboxes on these domains can't have a catch-all, so the domain step is skipped.
const SHARED_DOMAINS = new Set([
  'gmail.com',
  'googlemail.com',
  'outlook.com',
  'hotmail.com',
  'live.com',
  'msn.com',
  'icloud.com',
  'me.com',
  'mac.com',
  'yahoo.com',
  'ymail.com',
  'rocketmail.com',
  'yahoo.co.uk', 'yahoo.de', 'yahoo.fr', 'yahoo.it', 'yahoo.es', 'yahoo.ca', 'yahoo.com.au', 'yahoo.co.in',
  'aol.com',
  'aim.com',
  'gmx.com',
  'gmx.net',
  'gmx.de', 'gmx.at', 'gmx.ch', 'gmx.us', 'gmx.fr', 'gmx.es',
  'proton.me',
  'protonmail.com',
  'protonmail.ch',
  'pm.me',
  'fastmail.com',
  'fastmail.fm',
  'yandex.com',
  'mail.com',
]);

export function Onboarding() {
  const appName = useAppName();
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const { data: me } = useMe();
  const { data: accounts } = useAccounts();
  const { state: push } = usePushState();

  const [accountId, setAccountId] = useState<number | null>(params.get('account') ? Number(params.get('account')) : null);
  const [step, setStep] = useState<StepId>(Number(params.get('step')) ? 'domain' : params.get('account') || params.get('oauth_error') ? 'mailbox' : 'hello');
  const [server, setServer] = useState(false);
  const [enabling, setEnabling] = useState(false);
  const [savingCatchAll, setSavingCatchAll] = useState(false);
  const qc = useQueryClient();

  // Gmail / Outlook sign-in returns here with ?step=1&account=<id>
  useEffect(() => {
    if (params.get('account')) setAccountId(Number(params.get('account')));
    if (Number(params.get('step'))) setStep('domain');
  }, [params]);

  const account = accounts?.find((a) => a.id === accountId);
  const domain = account?.email.split('@')[1]?.toLowerCase();
  const wantsDomain = !domain || !SHARED_DOMAINS.has(domain);
  const wantsPush = push === null || push === 'off' || push === 'ios-needs-install';

  const inbox = accountId ? `/mail/${accountId}/INBOX` : '/';
  const open = () => navigate(inbox, { replace: true });
  const finish = () => (isDesktopApp ? setStep('pin') : open());

  // Skip steps that don't apply once we know enough about the account and this device.
  useEffect(() => {
    if (step === 'domain' && accounts && (!account || !wantsDomain)) setStep('notify');
    if (step === 'notify' && push !== null && !wantsPush) finish();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [step, accounts, account, wantsDomain, push, wantsPush]);

  const steps: StepId[] = ['mailbox', ...(wantsDomain ? (['domain'] as const) : []), ...(wantsPush ? (['notify'] as const) : []), ...(isDesktopApp ? (['pin'] as const) : [])];
  const index = Math.max(0, steps.indexOf(step));

  const setUpCatchAll = async (id: number) => {
    setSavingCatchAll(true);
    try {
      await api.post('/identities', {
        account_id: id,
        name: me?.name ?? '',
        email: `*@${domain}`,
        reply_to: '',
        signature: '',
        is_default: false,
        notify: true,
        can_send: true,
      });
      await qc.invalidateQueries({ queryKey: keys.identities });
      setStep('notify');
    } catch (e) {
      notifications.show({ title: 'Catch-all not set up', message: (e as Error).message });
    } finally {
      setSavingCatchAll(false);
    }
  };

  const turnOnPush = async () => {
    setEnabling(true);
    try {
      await enablePush();
      notifications.show({ icon: <IconBell size={16} />, message: 'Notifications are on for this device' });
      finish();
    } catch (e) {
      notifications.show({ title: 'Notifications not turned on', message: (e as Error).message });
    } finally {
      setEnabling(false);
    }
  };

  const copy: Record<Exclude<StepId, 'hello'>, { title: string; text: string }> = {
    mailbox: {
      title: 'Bring your email here',
      text: `Connect the address you want to read in ${appName}. Gmail, Outlook, Exchange and any IMAP mailbox work.`,
    },
    domain: {
      title: `Is ${account?.email ?? 'this'} a catch-all mailbox?`,
      text: `Catch-all means ${domain ?? 'your domain'} accepts mail to any address, like shop@ or hello@. ${appName} shows which address each mail was sent to and replies from it. New messages still send from ${account?.email ?? 'your main address'}, not from made-up ones.`,
    },
    notify: {
      title: 'Get notified about new mail',
      text: `This device will show an alert when new mail arrives, even when ${appName} is closed.`,
    },
    pin: {
      title: 'Protect your mail with a PIN?',
      text: `Your mail is stored encrypted on this computer. With a PIN, ${appName} only opens after you type it.`,
    },
  };

  if (step === 'hello') {
    return (
      <>
        <Welcome name={me?.name?.split(' ')[0]} onStart={() => setStep('mailbox')} onServer={isLocalApp ? () => setServer(true) : undefined} />
        <Sheet opened={server} onClose={() => setServer(false)} title="Connect to a server">
          <ServerForm />
        </Sheet>
      </>
    );
  }

  return (
    <div className="pm-auth" style={{ alignItems: 'flex-start' }}>
      <Stack w="100%" maw={520} gap={32}>
        <Group justify="space-between">
          <Logo size={32} withText={false} />
          <Group gap={10}>
            <Text fz={13} c="dimmed">
              Step {index + 1} of {steps.length}
            </Text>
            <Group gap={6} aria-hidden>
              {steps.map((s, i) => (
                <span
                  key={s}
                  style={{
                    width: i === index ? 24 : 8,
                    height: 8,
                    borderRadius: 8,
                    background: i <= index ? 'var(--pm-accent)' : 'var(--pm-border)',
                    transition: 'all 200ms cubic-bezier(0.2,0,0,1)',
                  }}
                />
              ))}
            </Group>
          </Group>
        </Group>

        <div key={step} className="pm-rise">
          <Title order={1} fz={32} lh="38px" style={{ letterSpacing: '-0.03em', textWrap: 'balance' }}>
            {copy[step].title}
          </Title>
          <Text fz={15} c="dimmed" mt={8}>
            {copy[step].text}
          </Text>
        </div>

        <Box key={`b${step}`} className="pm-rise">
          {step === 'mailbox' && (
            <AccountForm
              returnTo="/welcome"
              onDone={(a) => {
                setAccountId(a.id);
                setStep('domain');
              }}
            />
          )}
          {step === 'domain' && account && (
            <Stack>
              <Text fz={14} c="dimmed">
                With Yes, you reply from whichever @{domain} address a mail was sent to. New mail still comes from {account.email}.
              </Text>
              <Button size="lg" h={56} fullWidth loading={savingCatchAll} onClick={() => setUpCatchAll(account.id)}>
                Yes, catch-all for @{domain}
              </Button>
              <Button variant="default" size="lg" h={56} fullWidth disabled={savingCatchAll} onClick={() => setStep('notify')}>
                No, only {account.email}
              </Button>
              <Text fz={13} c="dimmed" ta="center">
                Not sure? Choose No. You can turn catch-all on later in Settings → Accounts.
              </Text>
            </Stack>
          )}
          {step === 'notify' && (
            <Stack>
              {push === 'ios-needs-install' ? (
                <div className="pm-card" style={{ padding: 20 }}>
                  <Stack gap={12}>
                    <Text fz={15} fw={600}>
                      On iPhone, add {appName} to your Home Screen first
                    </Text>
                    <IosInstallSteps />
                  </Stack>
                </div>
              ) : (
                <Button size="lg" h={56} fullWidth leftSection={<IconBell size={20} />} loading={enabling} onClick={turnOnPush}>
                  Turn on notifications
                </Button>
              )}
              <Button variant="default" size="lg" h={56} fullWidth onClick={finish}>
                {push === 'ios-needs-install' ? 'Open my inbox' : 'Maybe later'}
              </Button>
            </Stack>
          )}
          {step === 'pin' && (
            <Stack>
              <PinForm mode="set" page={inbox} onDone={open} />
              <Button variant="default" size="lg" h={56} fullWidth onClick={open}>
                No PIN
              </Button>
              <Text fz={13} c="dimmed" ta="center">
                You can set one later in Settings → This computer.
              </Text>
            </Stack>
          )}
        </Box>
      </Stack>
    </div>
  );
}
