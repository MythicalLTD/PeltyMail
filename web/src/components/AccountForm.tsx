import { useRef, useState, type ReactNode } from 'react';
import {
  Anchor,
  SegmentedControl,
  Button,
  Collapse,
  Group,
  Loader,
  NumberInput,
  PasswordInput,
  Select,
  SimpleGrid,
  Stack,
  Switch,
  Text,
  TextInput,
  UnstyledButton,
} from '@mantine/core';
import { useForm } from '@mantine/form';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import {
  IconAlertTriangle,
  IconAt,
  IconBrandApple,
  IconBrandGmail,
  IconBrandWindows,
  IconBrandYahoo,
  IconBuildingSkyscraper,
  IconCheck,
  IconChevronDown,
  IconExternalLink,
  IconInfoCircle,
  IconPlugConnected,
} from '@tabler/icons-react';
import { api, oauthStart, type Account, type AccountInput, type EwsAccountInput, type Security } from '../lib/api';
import { keys, useIdentities, useOAuthProviders } from '../hooks/data';

/** Flip catch-all on/off by creating or removing the `*@domain` identity for this mailbox. */
export function CatchAllSwitch({ account }: { account: Account }) {
  const { data: identities = [] } = useIdentities();
  const qc = useQueryClient();
  const domain = account.email.split('@')[1]?.toLowerCase() ?? '';
  const pattern = domain ? `*@${domain}` : '';
  const existing = identities.find((i) => i.account_id === account.id && i.email.toLowerCase() === pattern);
  const [busy, setBusy] = useState(false);

  if (!domain) return null;

  const toggle = async (on: boolean) => {
    setBusy(true);
    try {
      if (on && !existing) {
        await api.post('/identities', {
          account_id: account.id,
          name: account.name,
          email: pattern,
          reply_to: '',
          signature: '',
          is_default: false,
          notify: true,
          can_send: true,
        });
        notifications.show({ message: `Catch-all on for ${domain}` });
      } else if (!on && existing) {
        await api.del(`/identities/${existing.id}`);
        notifications.show({ message: `Catch-all off for ${domain}` });
      }
      await qc.invalidateQueries({ queryKey: keys.identities });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Switch
      label="Catch-all for this domain"
      description={`Tags mail to any @${domain} address and lets you reply from that exact address. New messages still send from ${account.email}, not from random *@ addresses.`}
      checked={!!existing}
      disabled={busy}
      onChange={(e) => toggle(e.currentTarget.checked)}
    />
  );
}

type PresetKey = 'gmail' | 'outlook' | 'exchange' | 'icloud' | 'yahoo' | 'proton' | 'fastmail' | 'aol' | 'gmx' | 'gmxde' | 'custom';

type Preset = {
  label: string;
  hint: string;
  icon: ReactNode;
  /** iOS Settings-style icon tile color */
  tint: string;
  domain: string;
  imap: [string, number, Security];
  smtp: [string, number, Security];
  /** shown above the password field */
  note?: string;
  help?: { label: string; url: string };
  /** provider that can link the mailbox with a sign-in instead of a password */
  oauth?: 'google' | 'microsoft';
  passwordLabel?: string;
};

const PRESETS: Record<PresetKey, Preset> = {
  gmail: {
    label: 'Gmail',
    hint: 'Gmail, Google Workspace',
    icon: <IconBrandGmail size={16} stroke={1.75} />,
    tint: '#EA4335',
    domain: 'gmail.com',
    imap: ['imap.gmail.com', 993, 'tls'],
    smtp: ['smtp.gmail.com', 465, 'tls'],
    note: 'Gmail needs an app password here, not your normal Google password.',
    help: { label: 'Create an app password', url: 'https://myaccount.google.com/apppasswords' },
    oauth: 'google',
  },
  outlook: {
    label: 'Outlook',
    hint: 'Outlook.com, Hotmail, Microsoft 365',
    icon: <IconBrandWindows size={16} stroke={1.75} />,
    tint: '#0078D4',
    domain: 'outlook.com',
    imap: ['outlook.office365.com', 993, 'tls'],
    smtp: ['smtp.office365.com', 587, 'starttls'],
    note: 'Microsoft may block password sign-in. If it fails, ask whoever runs this server to turn on Microsoft sign-in.',
    oauth: 'microsoft',
  },
  exchange: {
    label: 'Exchange',
    hint: 'Exchange Server · mail, calendar, contacts, tasks',
    icon: <IconBuildingSkyscraper size={16} stroke={1.75} />,
    tint: '#0F6CBD',
    domain: 'company.com',
    imap: ['', 993, 'tls'],
    smtp: ['', 587, 'starttls'],
    note: 'Use your work email and Exchange password. Mail goes through the server’s IMAP and SMTP (your IT team must have them turned on); calendar and contacts sync through Exchange Web Services. For Microsoft 365 or Outlook.com, choose Outlook instead.',
  },
  icloud: {
    label: 'iCloud',
    hint: 'iCloud, me.com',
    icon: <IconBrandApple size={16} stroke={1.75} />,
    tint: '#636366',
    domain: 'icloud.com',
    imap: ['imap.mail.me.com', 993, 'tls'],
    smtp: ['smtp.mail.me.com', 587, 'starttls'],
    note: 'iCloud needs an app-specific password, not your Apple ID password.',
    help: { label: 'Create one in your Apple Account', url: 'https://account.apple.com/account/manage' },
  },
  yahoo: {
    label: 'Yahoo',
    hint: 'Yahoo Mail, Ymail, Rocketmail',
    icon: <IconBrandYahoo size={16} stroke={1.75} />,
    tint: '#6001D2',
    domain: 'yahoo.com',
    imap: ['imap.mail.yahoo.com', 993, 'tls'],
    smtp: ['smtp.mail.yahoo.com', 465, 'tls'],
    note: 'Yahoo needs an app password, not your normal Yahoo password.',
    help: { label: 'Create an app password', url: 'https://login.yahoo.com/account/security/app-passwords' },
  },
  proton: {
    label: 'Proton Mail',
    hint: 'Requires Proton Mail Bridge',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#6D4AFF',
    domain: 'proton.me',
    imap: ['127.0.0.1', 1143, 'starttls'],
    smtp: ['127.0.0.1', 1025, 'starttls'],
    passwordLabel: 'Bridge password',
    note: 'Run Proton Mail Bridge on the same host and network namespace as the PeltyMail backend. Copy its IMAP/SMTP username, password, ports and security settings here. Use the credentials generated by Bridge, not your Proton account password. Bridge requires an eligible Proton plan.',
    help: { label: 'Set up Proton Mail Bridge', url: 'https://proton.me/support/protonmail-bridge-install' },
  },
  fastmail: {
    label: 'Fastmail',
    hint: 'App password or JMAP API token',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#1A5C96',
    domain: 'fastmail.com',
    imap: ['imap.fastmail.com', 993, 'tls'],
    smtp: ['smtp.fastmail.com', 465, 'tls'],
    note: 'Use a Fastmail app password with mail access. Your plan must include IMAP/SMTP. You can also connect with a JMAP API token.',
    help: { label: 'Fastmail connection settings', url: 'https://www.fastmail.help/hc/en-us/articles/1500000278342-Server-names-and-ports' },
  },
  aol: {
    label: 'AOL Mail',
    hint: 'AOL with an app password',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#FF0B00',
    domain: 'aol.com',
    imap: ['imap.aol.com', 993, 'tls'],
    smtp: ['smtp.aol.com', 465, 'tls'],
    note: 'Generate an AOL app password for this mail client and use your full email address as the username.',
    help: { label: 'Create an AOL app password', url: 'https://help.aol.com/articles/Create-and-manage-app-password' },
  },
  gmx: {
    label: 'GMX',
    hint: 'GMX.com and international accounts',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#1B449C',
    domain: 'gmx.com',
    imap: ['imap.gmx.com', 993, 'tls'],
    smtp: ['mail.gmx.com', 587, 'starttls'],
    passwordLabel: 'Password or app password',
    note: 'Enable POP3/IMAP access in your GMX mailbox settings first. If two-factor authentication is enabled, use an application-specific password.',
    help: { label: 'GMX server settings', url: 'https://support.gmx.com/pop-imap/imap/server.html' },
  },
  gmxde: {
    label: 'GMX Germany',
    hint: 'GMX.de, GMX.net',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#1B449C',
    domain: 'gmx.de',
    imap: ['imap.gmx.net', 993, 'tls'],
    smtp: ['mail.gmx.net', 587, 'starttls'],
    passwordLabel: 'Password or app password',
    note: 'Enable POP3/IMAP access in your GMX mailbox settings. Use an application-specific password when required by your account security settings.',
    help: { label: 'GMX Germany server settings', url: 'https://hilfe.gmx.net/pop-imap/imap/imap-serverdaten.html' },
  },
  custom: {
    label: 'Other email',
    hint: 'Your domain, Mailcow, or any IMAP server',
    icon: <IconAt size={16} stroke={1.75} />,
    tint: '#8E8E93',
    domain: 'yourdomain.com',
    imap: ['', 993, 'tls'],
    smtp: ['', 465, 'tls'],
  },
};

const PRIMARY_KEYS: PresetKey[] = ['gmail', 'outlook', 'icloud', 'yahoo'];
const MORE_KEYS: PresetKey[] = ['exchange', 'fastmail', 'proton', 'aol', 'gmx', 'gmxde'];

type DiscoveredServer = { host: string; port: number; security: Security };
type Discovered = {
  imap: DiscoveredServer | null;
  smtp: DiscoveredServer | null;
  username: 'email' | 'localpart' | null;
  source: 'preset' | 'autoconfig' | 'ispdb' | 'dns' | 'mx' | 'probe' | null;
  provider: string | null;
  untrusted_cert: boolean;
};

const SOURCE_TEXT: Record<NonNullable<Discovered['source']>, string> = {
  preset: 'known provider settings',
  autoconfig: 'published by your domain',
  ispdb: "from Thunderbird's provider list",
  dns: "from your domain's DNS records",
  mx: "from your domain's DNS records",
  probe: 'checked: they answer as mail servers',
};

const SECURITY = [
  { value: 'tls', label: 'SSL/TLS' },
  { value: 'starttls', label: 'STARTTLS' },
  { value: 'none', label: 'None' },
];

const defaultPort = (kind: 'imap' | 'smtp', s: Security) =>
  kind === 'imap' ? (s === 'tls' ? 993 : 143) : s === 'tls' ? 465 : s === 'starttls' ? 587 : 25;

export function AccountForm({
  account,
  onDone,
  submitLabel,
  returnTo,
}: {
  account?: Account;
  onDone?: (a: Account) => void;
  submitLabel?: string;
  /** where to land after a Gmail/Outlook sign-in */
  returnTo?: string;
}) {
  const [kind, setKind] = useState<'imap' | 'jmap' | 'ews'>('imap');
  const { data: providers } = useOAuthProviders();
  const qc = useQueryClient();
  const editing = !!account;
  const [preset, setPreset] = useState<PresetKey | null>(editing ? 'custom' : null);
  const [advanced, setAdvanced] = useState(editing);
  const autoFilled = useRef({ imap: '', smtp: '' });
  const lookedUp = useRef('');
  const [lookup, setLookup] = useState<{ state: 'looking' | 'done'; result?: Discovered; domain: string } | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [ewsSync, setEwsSync] = useState(true);
  const [ewsUrl, setEwsUrl] = useState('');

  const form = useForm<AccountInput & { smtp_same: boolean }>({
    initialValues: {
      name: account?.name ?? '',
      email: account?.email ?? '',
      imap_host: account?.imap_host ?? '',
      imap_port: account?.imap_port ?? 993,
      imap_security: account?.imap_security ?? 'tls',
      imap_username: account?.imap_username ?? '',
      imap_password: '',
      smtp_host: account?.smtp_host ?? '',
      smtp_port: account?.smtp_port ?? 465,
      smtp_security: account?.smtp_security ?? 'tls',
      smtp_username: account?.smtp_username ?? '',
      smtp_password: '',
      accept_invalid_certs: account?.accept_invalid_certs ?? false,
      notify: account?.notify ?? true,
      smtp_same: true,
    },
    validate: {
      email: (v) => (/^\S+@\S+\.\S+$/.test(v) ? null : 'Enter a valid email'),
      imap_password: (v) => (editing || v ? null : 'Required'),
      imap_username: (v) => (preset === 'proton' && !v.trim() ? 'Copy the username from Proton Mail Bridge' : null),
      imap_host: (v) => (v.trim() ? null : 'Required'),
      smtp_host: (v) => (v.trim() ? null : 'Required'),
    },
  });

  const pick = (key: PresetKey) => {
    const p = PRESETS[key];
    if (p.oauth && providers?.link.includes(p.oauth)) {
      oauthStart(p.oauth, 'link', returnTo);
      return;
    }
    applyPreset(key);
  };

  const applyPreset = (key: PresetKey) => {
    const p = PRESETS[key];
    setPreset(key);
    setKind(key === 'exchange' ? 'ews' : 'imap');
    setError(null);
    setAdvanced(key === 'proton');
    setLookup(null);
    lookedUp.current = '';
    autoFilled.current = { imap: '', smtp: '' };
    form.setValues({
      imap_username: '', smtp_username: '', imap_password: '', smtp_password: '', smtp_same: true,
      accept_invalid_certs: false,
      imap_host: p.imap[0],
      imap_port: p.imap[1],
      imap_security: p.imap[2],
      smtp_host: p.smtp[0],
      smtp_port: p.smtp[1],
      smtp_security: p.smtp[2],
    });
  };

  // "Other email": ask the server where this domain's mail lives (autoconfig, DNS, port probe).
  const discover = async (email: string) => {
    if (email === lookedUp.current) return;
    lookedUp.current = email;
    const domain = email.split('@')[1];
    setLookup({ state: 'looking', domain });
    let result: Discovered;
    try {
      result = await api.get<Discovered>(`/accounts/discover?email=${encodeURIComponent(email)}`);
    } catch {
      result = { imap: null, smtp: null, username: null, source: null, provider: null, untrusted_cert: false };
    }
    if (lookedUp.current !== email) return;

    if (result.provider && result.provider in PRESETS) {
      applyPreset(result.provider as PresetKey);
      lookedUp.current = email;
      setLookup({ state: 'done', result, domain });
      return;
    }
    // only replace hosts the user hasn't typed themselves
    const apply = (kind: 'imap' | 'smtp', s: DiscoveredServer | null) => {
      const current = form.getValues()[`${kind}_host`];
      if (!s || (current && current !== autoFilled.current[kind])) return;
      form.setFieldValue(`${kind}_host`, s.host);
      form.setFieldValue(`${kind}_port`, s.port);
      form.setFieldValue(`${kind}_security`, s.security);
      autoFilled.current[kind] = s.host;
    };
    apply('imap', result.imap);
    apply('smtp', result.smtp);
    if (result.username === 'localpart' && !form.getValues().imap_username) form.setFieldValue('imap_username', email.split('@')[0]);
    if (!result.imap || !result.smtp || result.untrusted_cert) setAdvanced(true);
    setLookup({ state: 'done', result, domain });
  };

  const onEmailBlur = () => {
    const e = form.values.email.trim().toLowerCase();
    if (!/^\S+@\S+\.\S+$/.test(e)) return;
    if (!editing && (preset === 'custom' || preset === 'exchange')) discover(e);
  };

  // Exchange: add the mailbox's calendar and contacts (EWS) and pull them once.
  const setupExchange = async (saved: Account) => {
    try {
      const r = await api.post<{ calendar_id: number; contact_source_id: number; task_list_id: number; memo_list_id: number }>(
        `/accounts/${saved.id}/exchange`,
        { url: ewsUrl.trim() || null },
      );
      const [cal, people] = await Promise.allSettled([
        api.post<{ synced: number }>(`/calendars/${r.calendar_id}/sync`),
        api.post<{ synced: number }>(`/contact-sources/${r.contact_source_id}/sync`),
        api.post<{ synced: number }>(`/task-lists/${r.task_list_id}/sync`),
        api.post<{ synced: number }>(`/task-lists/${r.memo_list_id}/sync`),
      ]);
      await qc.invalidateQueries({ queryKey: ['calendars'] });
      await qc.invalidateQueries({ queryKey: ['contact-sources'] });
      await qc.invalidateQueries({ queryKey: ['contacts'] });
      await qc.invalidateQueries({ queryKey: ['task-lists'] });
      const n = (x: PromiseSettledResult<{ synced: number }>) => (x.status === 'fulfilled' ? x.value.synced : null);
      notifications.show({
        icon: <IconCheck size={16} />,
        message: `Exchange calendar, contacts, tasks and notes added${n(cal) !== null ? ` · ${n(cal)} events` : ''}${n(people) !== null ? ` · ${n(people)} contacts` : ''}`,
      });
    } catch (e) {
      notifications.show({
        color: 'yellow',
        autoClose: 12000,
        message: `Mail is connected, but calendar, contacts, tasks and notes couldn't be set up: ${(e as Error).message} You can add them later from Calendar, Contacts, Tasks or Memos.`,
      });
    }
  };

  const submit = form.onSubmit(async (v) => {
    setLoading(true);
    setError(null);
    const body: AccountInput = {
      ...v,
      name: v.name.trim() || (preset && preset !== 'custom' ? PRESETS[preset].label : v.email.split('@')[1] || v.email),
      imap_username: v.imap_username || v.email,
      smtp_username: v.smtp_same ? v.imap_username || v.email : v.smtp_username,
      smtp_password: v.smtp_same ? v.imap_password : v.smtp_password,
    };
    try {
      const saved = editing ? await api.put<Account>(`/accounts/${account!.id}`, body) : await api.post<Account>('/accounts', body);
      await qc.invalidateQueries({ queryKey: keys.accounts });
      await qc.invalidateQueries({ queryKey: keys.identities });
      notifications.show({ icon: <IconCheck size={16} />, message: editing ? 'Account updated' : 'Account connected' });
      if (!editing && preset === 'exchange' && ewsSync) await setupExchange(saved);
      onDone?.(saved);
    } catch (e) {
      setError((e as Error).message);
      if (preset === 'custom' || preset === 'exchange') setAdvanced(true);
    } finally {
      setLoading(false);
    }
  });

  if (!preset) return <ProviderPicker onPick={pick} />;

  const p = PRESETS[preset];
  const header = !editing && (
    <Group justify="space-between" wrap="nowrap">
      <Group gap={12} wrap="nowrap">
        <span className="pm-settings-icon" style={{ background: p.tint }}>
          {p.icon}
        </span>
        <Text fz={17} fw={600}>
          {p.label}
        </Text>
      </Group>
      <Button variant="subtle" color="gray" size="compact-md" onClick={() => { lookedUp.current = ''; setLookup(null); setPreset(null); setKind('imap'); }}>
        Change
      </Button>
    </Group>
  );

  if (kind === 'ews' && !editing) {
    return (
      <Stack>
        {header}
        <EwsForm onDone={onDone} />
        <Anchor component="button" type="button" fz={14} c="dimmed" onClick={() => setKind('imap')}>
          Use IMAP/SMTP for mail instead
        </Anchor>
      </Stack>
    );
  }

  if (kind === 'jmap' && !editing) {
    return (
      <Stack>
        {header}
        <JmapForm onDone={onDone} />
        <Anchor component="button" type="button" fz={14} c="dimmed" onClick={() => setKind('imap')}>
          Use a regular email server (IMAP) instead
        </Anchor>
      </Stack>
    );
  }

  const appPassword = !editing && !!p.help && !p.passwordLabel;
  const errorHint = preset === 'proton'
    ? 'Check that Bridge is running next to the PeltyMail backend. Copy its generated username and password, confirm ports and security, and check the self-signed certificate option if needed.'
    : appPassword
    ? `Check your email address and make sure you pasted an app password. Your normal ${p.label} password won't work here.`
    : preset === 'exchange' && !editing
      ? 'Check your email and password. If your username differs from your email, enter it as DOMAIN\\user under Server settings. Your IT team can confirm the IMAP and SMTP server names and that IMAP is enabled.'
    : preset === 'custom' && !editing
      ? 'Check your email and password. If both are right, the server names below may be wrong. Your email provider can tell you the correct ones.'
      : 'Check your email, password and server settings, then try again.';

  return (
    <form onSubmit={submit}>
      <Stack>
        {header}
        {p.note && !editing && (
          <Group gap={12} wrap="nowrap" align="flex-start" className="pm-card" p={16} style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
            <IconInfoCircle size={20} color="var(--pm-text-2)" style={{ flexShrink: 0 }} />
            <Stack gap={6}>
              <Text fz={14}>{p.note}</Text>
              {p.help && (
                <Anchor href={p.help.url} target="_blank" rel="noreferrer" fz={14} fw={600} c="var(--pm-text)">
                  {p.help.label} <IconExternalLink size={14} style={{ verticalAlign: -2 }} />
                </Anchor>
              )}
            </Stack>
          </Group>
        )}
        {editing && (
          <TextInput
            label="Title in sidebar"
            description="Shown above this mailbox’s folders (e.g. Work, Mythical)."
            placeholder="e.g. Mythical"
            size="md"
            {...form.getInputProps('name')}
          />
        )}
        <TextInput
          label="Email address"
          placeholder={`you@${p.domain}`}
          inputMode="email"
          autoComplete="email"
          autoCapitalize="none"
          size="md"
          {...form.getInputProps('email')}
          onBlur={onEmailBlur}
        />
        {!editing && lookup && <LookupStatus lookup={lookup} provider={p.label} />}
        <PasswordInput
          label={p.passwordLabel || (appPassword ? 'App password' : 'Password')}
          description={editing ? undefined : 'Stored encrypted on this server and only used to fetch and send your mail.'}
          placeholder={editing ? 'Leave empty to keep' : ''}
          autoComplete="off"
          size="md"
          {...form.getInputProps('imap_password')}
        />
        {editing && account && <CatchAllSwitch account={account} />}

          <UnstyledButton className="pm-disclosure" onClick={() => setAdvanced((a) => !a)} aria-expanded={advanced}>
            <Group gap={8} justify="space-between" wrap="nowrap" px={16} py={14}>
              <div style={{ minWidth: 0 }}>
                <Text fz={15} fw={500}>
                  Server settings
                </Text>
                <Text fz={13} c="dimmed" truncate>
                  {form.values.imap_host || form.values.smtp_host
                    ? `${form.values.imap_host || '?'} · ${form.values.smtp_host || '?'}`
                    : 'Found automatically from your email address'}
                </Text>
              </div>
              <IconChevronDown size={18} style={{ transform: advanced ? 'rotate(180deg)' : undefined, transition: 'transform 150ms', flexShrink: 0 }} />
            </Group>
          </UnstyledButton>

        <Collapse expanded={advanced}>
          <Stack>
            <Text className="pm-eyebrow" mt={8}>
              Incoming (IMAP)
            </Text>
            <SimpleGrid cols={{ base: 1, sm: 3 }}>
              <TextInput label="Host" placeholder="imap.example.com" autoCapitalize="none" {...form.getInputProps('imap_host')} />
              <NumberInput label="Port" min={1} max={65535} {...form.getInputProps('imap_port')} />
              <Select
                label="Security"
                data={SECURITY}
                allowDeselect={false}
                {...form.getInputProps('imap_security')}
                onChange={(v) => {
                  form.setFieldValue('imap_security', v as Security);
                  form.setFieldValue('imap_port', defaultPort('imap', v as Security));
                }}
              />
            </SimpleGrid>
            <TextInput
              label={preset === 'proton' ? 'Bridge username' : 'Username'}
              placeholder={preset === 'proton' ? 'Copy from Bridge account settings' : preset === 'exchange' ? 'Your email address, or DOMAIN\\user' : 'Usually your email address'}
              autoCapitalize="none"
              {...form.getInputProps('imap_username')}
            />

            <Text className="pm-eyebrow" mt="sm">
              Outgoing (SMTP)
            </Text>
            <SimpleGrid cols={{ base: 1, sm: 3 }}>
              <TextInput label="Host" placeholder="smtp.example.com" autoCapitalize="none" {...form.getInputProps('smtp_host')} />
              <NumberInput label="Port" min={1} max={65535} {...form.getInputProps('smtp_port')} />
              <Select
                label="Security"
                data={SECURITY}
                allowDeselect={false}
                {...form.getInputProps('smtp_security')}
                onChange={(v) => {
                  form.setFieldValue('smtp_security', v as Security);
                  form.setFieldValue('smtp_port', defaultPort('smtp', v as Security));
                }}
              />
            </SimpleGrid>
            <Switch label="Use the same login for SMTP" {...form.getInputProps('smtp_same', { type: 'checkbox' })} />
            {!form.values.smtp_same && (
              <SimpleGrid cols={{ base: 1, sm: 2 }}>
                <TextInput label="SMTP username" autoCapitalize="none" {...form.getInputProps('smtp_username')} />
                <PasswordInput label="SMTP password" placeholder={editing ? 'Leave empty to keep' : ''} {...form.getInputProps('smtp_password')} />
              </SimpleGrid>
            )}
            <Switch
              label="Accept self-signed / invalid certificates"
              description={preset === 'proton' ? 'Bridge uses a self-signed certificate. Enable only for your own local Bridge connection.' : 'Only for servers you trust, e.g. a fresh Mailcow on your own network.'}
              {...form.getInputProps('accept_invalid_certs', { type: 'checkbox' })}
            />
          </Stack>
        </Collapse>

        {!editing && preset === 'exchange' && (
          <Stack gap={8}>
            <Switch
              label="Sync calendar and contacts"
              description="Two-way sync with your Exchange calendar and Contacts folder."
              checked={ewsSync}
              onChange={(e) => setEwsSync(e.currentTarget.checked)}
            />
            {ewsSync && advanced && (
              <TextInput
                label="Exchange Web Services URL"
                placeholder="Found automatically"
                description="Only if it isn't found: e.g. https://mail.company.com/EWS/Exchange.asmx"
                autoCapitalize="none"
                value={ewsUrl}
                onChange={(e) => setEwsUrl(e.currentTarget.value)}
              />
            )}
          </Stack>
        )}

        {editing && <Switch label="Push notifications for new mail in this account" {...form.getInputProps('notify', { type: 'checkbox' })} />}

        {error && (
          <Group gap={12} wrap="nowrap" align="flex-start" className="pm-card" p={16} style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }} role="alert">
            <IconAlertTriangle size={20} color="var(--pm-negative)" style={{ flexShrink: 0 }} />
            <Stack gap={4}>
              <Text fz={15} fw={600}>
                Couldn't sign in to your mailbox
              </Text>
              <Text fz={14}>{errorHint}</Text>
              <Text fz={12} c="dimmed" style={{ wordBreak: 'break-word' }}>
                {error}
              </Text>
            </Stack>
          </Group>
        )}

        <Button
          type="submit"
          size="lg"
          h={56}
          fullWidth
          loading={loading || lookup?.state === 'looking'}
          leftSection={<IconPlugConnected size={18} />}
        >
          {submitLabel ?? (editing ? 'Test & save' : 'Connect')}
        </Button>
        {!editing && (
          <Text fz={13} c="dimmed" ta="center">
            We test the connection before saving. This can take a few seconds.
          </Text>
        )}
        {!editing && (preset === 'custom' || preset === 'fastmail') && (
          <Anchor component="button" type="button" fz={14} c="dimmed" onClick={() => setKind('jmap')}>
            Using Fastmail or another JMAP server? Connect with JMAP
          </Anchor>
        )}
      </Stack>
    </form>
  );
}

function LookupStatus({ lookup, provider }: { lookup: { state: 'looking' | 'done'; result?: Discovered; domain: string }; provider: string }) {
  const r = lookup.result;
  let icon: ReactNode;
  let text: ReactNode;
  if (lookup.state === 'looking') {
    icon = <Loader size={14} color="var(--pm-text-2)" />;
    text = `Looking up the mail servers for ${lookup.domain}…`;
  } else if (r?.provider) {
    icon = <IconCheck size={16} color="var(--pm-positive)" />;
    text = `Mail for ${lookup.domain} is handled by ${provider}, so we switched to ${provider} settings.`;
  } else if (r?.imap && r?.smtp) {
    icon = <IconCheck size={16} color="var(--pm-positive)" />;
    text = (
      <>
        Found <b>{r.imap.host}</b>
        {r.smtp.host !== r.imap.host && (
          <>
            {' '}
            and <b>{r.smtp.host}</b>
          </>
        )}
        {r.source && ` (${SOURCE_TEXT[r.source]})`}.
        {r.untrusted_cert &&
          " Its security certificate isn't valid for that name. If it's your own server, turn on 'Accept self-signed / invalid certificates' below; otherwise ask your provider for the right server name."}
      </>
    );
    if (r.untrusted_cert) icon = <IconAlertTriangle size={16} color="var(--pm-negative)" />;
  } else {
    icon = <IconAlertTriangle size={16} color="var(--pm-negative)" />;
    text = `Couldn't find the mail servers for ${lookup.domain} automatically. Ask your email provider for the IMAP and SMTP server names and enter them under Server settings.`;
  }
  return (
    <Group gap={8} wrap="nowrap" align="flex-start" mt={-6} aria-live="polite">
      <span style={{ display: 'grid', placeItems: 'center', height: 20, flexShrink: 0 }}>{icon}</span>
      <Text fz={13} c="dimmed" style={{ wordBreak: 'break-word' }}>
        {text}
      </Text>
    </Group>
  );
}

function matchPreset(key: PresetKey, q: string) {
  if (!q) return true;
  const p = PRESETS[key];
  return `${p.label} ${p.hint} ${p.domain}`.toLowerCase().includes(q);
}

function ProviderButton({ presetKey, onPick }: { presetKey: PresetKey; onPick: (key: PresetKey) => void }) {
  const p = PRESETS[presetKey];
  return (
    <UnstyledButton
      type="button"
      className="pm-provider-btn"
      onClick={() => onPick(presetKey)}
      aria-label={`Connect ${p.label}`}
    >
      <span className="pm-settings-icon" style={{ background: p.tint }} aria-hidden>
        {p.icon}
      </span>
      <span className="pm-provider-btn-text">
        <Text fz={16} fw={600} lh={1.25}>
          {p.label}
        </Text>
        <Text fz={13} c="dimmed" lh={1.3}>
          {p.hint}
        </Text>
      </span>
      <Text className="pm-provider-btn-action" fz={14} fw={600}>
        Choose
      </Text>
    </UnstyledButton>
  );
}

function ProviderPicker({ onPick }: { onPick: (key: PresetKey) => void }) {
  const [search, setSearch] = useState('');
  const q = search.trim().toLowerCase();
  const primary = PRIMARY_KEYS.filter((k) => matchPreset(k, q));
  const more = MORE_KEYS.filter((k) => matchPreset(k, q));
  const showCustom = !q || matchPreset('custom', q) || (primary.length === 0 && more.length === 0);

  return (
    <Stack gap={18}>
      <TextInput
        aria-label="Find email provider"
        placeholder="Search providers"
        value={search}
        onChange={(e) => setSearch(e.currentTarget.value)}
        size="md"
      />
      {primary.length > 0 && (
        <Stack gap={8}>
          <Text className="pm-provider-section">Popular</Text>
          {primary.map((key) => (
            <ProviderButton key={key} presetKey={key} onPick={onPick} />
          ))}
        </Stack>
      )}
      {more.length > 0 && (
        <Stack gap={8}>
          <Text className="pm-provider-section">More providers</Text>
          {more.map((key) => (
            <ProviderButton key={key} presetKey={key} onPick={onPick} />
          ))}
        </Stack>
      )}
      {showCustom && (
        <Stack gap={8}>
          <Text className="pm-provider-section">Anything else</Text>
          <ProviderButton presetKey="custom" onPick={onPick} />
          <Text size="sm" c="dimmed" px={4}>
            Works with any IMAP/SMTP host: Mailcow, Stalwart, cPanel or your own domain.
          </Text>
        </Stack>
      )}
      {primary.length === 0 && more.length === 0 && !showCustom && (
        <Text size="sm" c="dimmed" px={4}>
          No match. Try another name, or use Other email with IMAP settings.
        </Text>
      )}
    </Stack>
  );
}


/** "webmail.example.org" or "https://webmail.example.org/owa" → an https URL, or '' */
const httpsUrl = (v: string | null | undefined) => {
  const t = (v ?? '').trim();
  return !t ? '' : /^[a-z][a-z0-9+.-]*:/i.test(t) ? t : `https://${t}`;
};

function EwsForm({ onDone }: { onDone?: (a: Account) => void }) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [advanced, setAdvanced] = useState(false);
  // `username` holds what the user signs in with: an email address or DOMAIN\user.
  const form = useForm<EwsAccountInput>({ initialValues: { username: '', password: '', host_url: '', webmail_url: '', oab_url: '', email: '' } });
  const login = form.values.username.trim();
  const domainLogin = !!login && !login.includes('@');
  const save = form.onSubmit(async (values) => {
    if (domainLogin && !values.webmail_url?.trim() && !values.host_url.trim() && !values.email?.trim()) {
      setError('With a username like DOMAIN\\user, enter your webmail address so the server can be found.');
      return;
    }
    setBusy(true);
    setError('');
    try {
      const a = await api.post<Account>('/accounts/ews', {
        username: login,
        email: values.email?.trim() || (domainLogin ? '' : login),
        password: values.password,
        webmail_url: httpsUrl(values.webmail_url) || null,
        host_url: httpsUrl(values.host_url),
        oab_url: httpsUrl(values.oab_url),
      });
      await Promise.all([qc.invalidateQueries({ queryKey: keys.accounts }), qc.invalidateQueries({ queryKey: keys.identities })]);
      notifications.show({ message: <>Connected {a.email}. {a.webmail_url && (
        <Anchor href={a.webmail_url} target="_blank" rel="noopener noreferrer">Open webmail</Anchor>
      )}</> });
      onDone?.(a);
    } catch (e) {
      setError((e as Error).message);
      setAdvanced(true);
    } finally {
      setBusy(false);
    }
  });
  return (
    <form onSubmit={save}>
      <Stack>
        <TextInput
          label="Email or username"
          description="What you sign in to webmail with, e.g. you@example.org or DOMAIN\user."
          placeholder="you@example.org"
          required
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
          {...form.getInputProps('username')}
        />
        <PasswordInput label="Password" required autoComplete="current-password" {...form.getInputProps('password')} />
        <TextInput
          label={domainLogin ? 'Webmail address' : 'Webmail address (optional)'}
          description="The page you open in a browser, e.g. webmail.example.org. It helps find your server."
          placeholder="webmail.example.org"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          {...form.getInputProps('webmail_url')}
        />
        <Anchor component="button" type="button" fz={14} c="dimmed" onClick={() => setAdvanced((v) => !v)} aria-expanded={advanced}>
          {advanced ? 'Hide advanced settings' : 'Advanced: email address or server addresses'}
        </Anchor>
        <Collapse expanded={advanced}>
          <Stack>
            {domainLogin && (
              <TextInput label="Mailbox email address" description="Leave empty to get it from Exchange after signing in." type="email" autoComplete="email" autoCapitalize="none" {...form.getInputProps('email')} />
            )}
            <TextInput label="EWS URL" description="Leave empty to find it automatically. Evolution calls this Host URL." placeholder="https://mail.example.org/EWS/Exchange.asmx" autoCapitalize="none" spellCheck={false} {...form.getInputProps('host_url')} />
            <TextInput label="OAB URL" description="Leave empty to find it automatically. Used for the offline address book." placeholder="https://mail.example.org/OAB/…/" autoCapitalize="none" spellCheck={false} {...form.getInputProps('oab_url')} />
          </Stack>
        </Collapse>
        {error && <Text role="alert" c="red">{error}</Text>}
        <Button type="submit" size="lg" loading={busy}>Connect</Button>
        {busy && <Text fz={13} c="dimmed" ta="center" role="status">Finding your Exchange server… this can take up to a minute.</Text>}
      </Stack>
    </form>
  );
}

/** JMAP (Fastmail, Stalwart, Cyrus…): a URL and a password or API token. */
function JmapForm({ onDone }: { onDone?: (a: Account) => void }) {
  const qc = useQueryClient();
  const [url, setUrl] = useState('https://api.fastmail.com/jmap/session');
  const [bearer, setBearer] = useState(true);
  const [username, setUsername] = useState('');
  const [secret, setSecret] = useState('');
  const [email, setEmail] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      const a = await api.post<Account>('/accounts/jmap', { url, bearer, username, secret, email: email || null, name: name || null });
      await qc.invalidateQueries({ queryKey: keys.accounts });
      await qc.invalidateQueries({ queryKey: keys.identities });
      notifications.show({ message: `Connected ${a.email}` });
      onDone?.(a);
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Stack>
      <TextInput label="JMAP URL" value={url} onChange={(e) => setUrl(e.currentTarget.value)} description="Fastmail: https://api.fastmail.com/jmap/session · Stalwart: https://mail.yourdomain.com" />
      <SegmentedControl
        value={bearer ? 'token' : 'password'}
        onChange={(v) => setBearer(v === 'token')}
        data={[
          { value: 'token', label: 'API token' },
          { value: 'password', label: 'Username + password' },
        ]}
      />
      {!bearer && <TextInput label="Username" value={username} onChange={(e) => setUsername(e.currentTarget.value)} autoCapitalize="none" />}
      <PasswordInput
        label={bearer ? 'API token' : 'Password or app password'}
        value={secret}
        onChange={(e) => setSecret(e.currentTarget.value)}
        description={bearer ? 'Fastmail: Settings → Privacy & Security → API tokens (Email + Email submission)' : undefined}
      />
      <TextInput label="Email address (optional)" placeholder="Found automatically" value={email} onChange={(e) => setEmail(e.currentTarget.value)} autoCapitalize="none" />
      <TextInput label="Name (optional)" placeholder="e.g. Fastmail" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <Button size="lg" onClick={save} loading={busy}>
        Connect
      </Button>
    </Stack>
  );
}
