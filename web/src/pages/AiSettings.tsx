import { useEffect, useState, type ComponentType, type ReactNode } from 'react';
import { Autocomplete, Box, Button, Group, MultiSelect, PasswordInput, SegmentedControl, Select, Stack, Switch, Text, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { api } from '../lib/api';
import { useAi, type AiPrefs, type AiSettings, type ProviderInfo } from '../lib/ai';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { chosenLanguages, LANGUAGES } from '../lib/spell/languages';
import { ListRow, Group as RowGroup } from '../components/ui';

type PageComp = ComponentType<{ title: string; back?: boolean; action?: ReactNode; children: ReactNode }>;

const PRESETS = [
  { id: 'openai', label: 'OpenAI', kind: 'openai', url: '', local: false },
  { id: 'anthropic', label: 'Anthropic (Claude)', kind: 'anthropic', url: '', local: false },
  { id: 'openrouter', label: 'OpenRouter', kind: 'openai', url: 'https://openrouter.ai/api/v1', local: false },
  { id: 'mistral', label: 'Mistral', kind: 'openai', url: 'https://api.mistral.ai/v1', local: false },
  { id: 'ollama', label: 'Ollama (on your computer)', kind: 'openai', url: 'http://localhost:11434/v1', local: true },
  { id: 'lmstudio', label: 'LM Studio (on your computer)', kind: 'openai', url: 'http://localhost:1234/v1', local: true },
  { id: 'custom', label: 'Other, compatible with OpenAI', kind: 'openai', url: null, local: true },
] as const;

const TOOLS: [string, string][] = [
  ['mail', 'Read and search mail, write drafts'],
  ['notes', 'Read notes'],
  ['calendar', 'Read the calendar'],
  ['contacts', 'Search contacts'],
  ['actions', 'Move and delete mail, add events (asks first)'],
];

const presetOf = (p: ProviderInfo) =>
  (PRESETS.find((x) => x.kind === p.kind && x.url !== null && x.url === p.base_url.replace(/\/$/, '')) ?? PRESETS[PRESETS.length - 1]!).id as string;

const fail = (e: unknown) => notifications.show({ color: 'red', message: (e as Error).message });

function ProviderForm({ saved, server, onSave, children }: { saved: ProviderInfo; server?: boolean; onSave: (p: object) => Promise<void>; children?: ReactNode }) {
  const [p, setP] = useState(saved);
  const [preset, setPreset] = useState(presetOf(saved));
  const [key, setKey] = useState('');
  const [embedKey, setEmbedKey] = useState('');
  const [models, setModels] = useState<string[]>([]);
  const [embedModels, setEmbedModels] = useState<string[]>([]);
  const [busy, setBusy] = useState('');
  useEffect(() => {
    setP(saved);
    setPreset((cur) => (cur === 'custom' ? cur : presetOf(saved)));
  }, [saved]);

  const chosen = PRESETS.find((x) => x.id === preset)!;
  const input = () => ({ kind: p.kind, base_url: p.base_url, model: p.model, api_key: key || undefined, embed_model: p.embed_model, embed_url: p.embed_url, embed_key: embedKey || undefined });
  const load = async (embed: boolean) => {
    setBusy(embed ? 'embed' : 'models');
    try {
      const r = await api.post<{ models: string[] }>('/ai/models', { server: !!server, embed, provider: input() });
      (embed ? setEmbedModels : setModels)(r.models);
      if (!r.models.length) notifications.show({ message: 'The server lists no models. Type the name instead.' });
    } catch (e) {
      fail(e);
    } finally {
      setBusy('');
    }
  };
  const save = async () => {
    setBusy('save');
    try {
      await onSave(input());
      setKey('');
      setEmbedKey('');
      notifications.show({ message: 'Saved' });
    } catch (e) {
      fail(e);
    } finally {
      setBusy('');
    }
  };
  return (
    <Stack p={14} gap={12}>
      <Select
        label="Provider"
        allowDeselect={false}
        value={preset}
        data={PRESETS.map((x) => ({ value: x.id, label: x.label }))}
        onChange={(v) => {
          const next = PRESETS.find((x) => x.id === v)!;
          setPreset(next.id);
          setModels([]);
          if (next.id !== preset) setP({ ...p, kind: next.kind, base_url: next.url ?? '', model: '', has_key: false });
        }}
      />
      {chosen.local && (
        <TextInput
          label="Address"
          description="As seen from the PeltyMail server: localhost is the computer the server runs on."
          placeholder="http://192.168.1.20:11434/v1"
          value={p.base_url}
          onChange={(e) => setP({ ...p, base_url: e.currentTarget.value })}
        />
      )}
      <PasswordInput
        label={chosen.local ? 'API key, if it needs one' : 'API key'}
        placeholder={p.has_key ? 'Saved. Type to replace it.' : ''}
        autoComplete="off"
        value={key}
        onChange={(e) => setKey(e.currentTarget.value)}
      />
      <Group align="flex-end" gap={8} wrap="nowrap">
        <Autocomplete label="Model" style={{ flex: 1 }} data={models} limit={100} value={p.model} onChange={(model) => setP((c) => ({ ...c, model }))} />
        <Button variant="default" loading={busy === 'models'} onClick={() => void load(false)}>Show models</Button>
      </Group>
      <Text size="sm" fw={600} mt={6}>Search by meaning (optional)</Text>
      <Text size="xs" c="dimmed">Needs an embedding model, such as text-embedding-3-small from OpenAI or nomic-embed-text in Ollama.</Text>
      <Group align="flex-end" gap={8} wrap="nowrap">
        <Autocomplete label="Embedding model" style={{ flex: 1 }} data={embedModels} limit={100} value={p.embed_model} onChange={(embed_model) => setP((c) => ({ ...c, embed_model }))} />
        <Button variant="default" loading={busy === 'embed'} onClick={() => void load(true)}>Show models</Button>
      </Group>
      <TextInput
        label="Its address, if it is somewhere else"
        placeholder={p.kind === 'anthropic' ? 'Anthropic has none, for example http://localhost:11434/v1' : ''}
        value={p.embed_url}
        onChange={(e) => setP({ ...p, embed_url: e.currentTarget.value })}
      />
      {p.embed_url && <PasswordInput label="Its API key" autoComplete="off" placeholder={p.has_embed_key ? 'Saved. Type to replace it.' : ''} value={embedKey} onChange={(e) => setEmbedKey(e.currentTarget.value)} />}
      {children}
      <Button loading={busy === 'save'} onClick={() => void save()}>Save</Button>
    </Stack>
  );
}

function Assistant({ ai, change }: { ai: AiSettings; change: (body: object) => Promise<void> }) {
  const { prefs } = ai;
  const [instructions, setInstructions] = useState(prefs.instructions);
  const [language, setLanguage] = useState(prefs.language);
  const [testing, setTesting] = useState(false);
  const set = (patch: Partial<AiPrefs>) => change({ prefs: { ...prefs, instructions, language, ...patch } }).catch(fail);
  const own = prefs.own || !ai.server.offered;
  const indexing = prefs.semantic && ai.can_embed;
  return (
    <>
      <RowGroup title="Model" footer="Your key is stored encrypted on the server and never shown again.">
        {ai.server.offered && ai.own_allowed && (
          <Box p={14} pb={0}>
            <SegmentedControl fullWidth value={own ? 'own' : 'server'} onChange={(v) => void set({ own: v === 'own' })} data={[{ value: 'server', label: `This server's (${ai.server.model})` }, { value: 'own', label: 'My own' }]} />
          </Box>
        )}
        {own && ai.own_allowed ? (
          <ProviderForm saved={ai.provider} onSave={(provider) => change({ provider, prefs: { ...prefs, own: true } })}>
            {!ai.private_allowed && <Text size="xs" c="dimmed">Models in the server's own network, such as Ollama, are only open to administrators unless they allow it for everyone.</Text>}
          </ProviderForm>
        ) : !ai.server.offered ? (
          <Text p={14} size="sm" c="dimmed">There is no AI on this server, and own keys are turned off. Ask your administrator.</Text>
        ) : null}
        <Box p={14} pt={own ? 0 : 14}>
          <Button
            fullWidth
            variant="default"
            loading={testing}
            disabled={!ai.ready}
            onClick={async () => {
              setTesting(true);
              try {
                const r = await api.post<{ answer: string }>('/ai/test');
                notifications.show({ title: 'It works', message: r.answer });
              } catch (e) {
                fail(e);
              } finally {
                setTesting(false);
              }
            }}
          >
            Test
          </Button>
          {ai.problem && <Text size="sm" c="dimmed" mt={8}>{ai.problem}</Text>}
        </Box>
      </RowGroup>

      <RowGroup title="Help with mail" footer="Encrypted mail is never given to the AI.">
        <Box p={14} pb={0}>
          <Text size="sm" fw={600} mb={6}>Summary above mails</Text>
          <SegmentedControl
            fullWidth
            value={prefs.summaries}
            onChange={(v) => void set({ summaries: v as AiPrefs['summaries'] })}
            data={[{ value: 'all', label: 'Every mail' }, { value: 'long', label: 'Long ones' }, { value: 'off', label: 'When I ask' }]}
          />
          {prefs.summaries !== 'off' && <Text size="xs" c="dimmed" mt={6}>{prefs.summaries === 'all' ? 'Every mail' : 'A long mail'} you open is sent to your model once.</Text>}
        </Box>
        <Stack p={14} gap={12}>
          <Textarea label="Your wishes" placeholder="Keep it short. I say “Hi”, never “Dear”. I work in sales at a bakery." autosize minRows={2} maxRows={8} maxLength={4000} value={instructions} onChange={(e) => setInstructions(e.currentTarget.value)} onBlur={() => instructions !== prefs.instructions && void set({})} />
          <TextInput label="Language of answers and summaries" placeholder="The same as the mail" maxLength={40} value={language} onChange={(e) => setLanguage(e.currentTarget.value)} onBlur={() => language !== prefs.language && void set({})} />
        </Stack>
      </RowGroup>

      <RowGroup title="What the assistant may use" footer="It can never send mail by itself. Applies to new chats.">
        {TOOLS.map(([name, label]) => (
          <Box key={name} className="pm-settings-switch">
            <Switch size="md" label={label} checked={prefs.tools.includes(name)} onChange={(e) => void set({ tools: e.currentTarget.checked ? [...prefs.tools, name] : prefs.tools.filter((t) => t !== name) })} />
          </Box>
        ))}
      </RowGroup>

      <RowGroup title="Search by meaning" footer="Finds “car” when you ask for “vehicle”. For this, the text of all your mail is sent to the embedding model once.">
        <Box className="pm-settings-switch">
          <Switch size="md" label="Search by meaning" disabled={!ai.can_embed && !prefs.semantic} checked={prefs.semantic} onChange={(e) => void set({ semantic: e.currentTarget.checked })} />
        </Box>
        {!ai.can_embed ? (
          <Text px={16} pb={12} size="sm" c="dimmed">Choose an embedding model above first.</Text>
        ) : indexing ? (
          <Text px={16} pb={12} size="sm" c={ai.index.error ? 'red' : 'dimmed'}>
            {ai.index.error ? `${ai.index.error} It is tried again in a few minutes.` : ai.index.total ? `${ai.index.done.toLocaleString()} of ${ai.index.total.toLocaleString()} mails are ready` : 'Starting…'}
          </Text>
        ) : null}
      </RowGroup>

      <RowGroup>
        <ListRow
          title="Delete all chats"
          danger
          chevron={false}
          onClick={() => {
            if (!window.confirm('Delete all your chats with the assistant?')) return;
            api.del('/ai/chats').then(() => notifications.show({ message: 'Deleted' }), fail);
          }}
        />
      </RowGroup>
    </>
  );
}

function ServerSettings({ admin, onSaved }: { admin: NonNullable<AiSettings['admin']>; onSaved: (s: AiSettings) => void }) {
  const [flags, setFlags] = useState({ enabled: admin.enabled, own_keys: admin.own_keys, own_private: admin.own_private });
  const sw = (name: keyof typeof flags, label: string, description?: string) => (
    <Switch label={label} description={description} checked={flags[name]} onChange={(e) => setFlags({ ...flags, [name]: e.currentTarget.checked })} />
  );
  return (
    <RowGroup title="For everyone on this server" footer="Only administrators see this. Everyone still turns the assistant on for themselves.">
      <ProviderForm server saved={admin.provider} onSave={async (provider) => onSaved(await api.put<AiSettings>('/admin/ai', { ...flags, provider }))}>
        {sw('enabled', 'Offer this model to everyone')}
        {sw('own_keys', 'People may use their own provider')}
        {sw('own_private', 'Also in the network of this server', 'Lets everyone use models such as Ollama there. It also lets them reach other machines in it.')}
      </ProviderForm>
    </RowGroup>
  );
}

const ALL = Object.keys(LANGUAGES);

export function SpellingSettings() {
  const { data: prefs } = usePrefs();
  const save = useSavePrefs();
  if (!prefs) return null;
  const pref = prefs.spell_langs ?? '';
  const words = prefs.spell_words ?? [];
  const active = chosenLanguages(pref);
  const put = (patch: { spell_langs?: string; spell_words?: string[] }) => void save(patch).catch(fail);
  return (
    <RowGroup title="Spelling" footer="Works without AI. The check happens on this device, no text is sent anywhere.">
      <Box className="pm-settings-switch">
        <Switch size="md" label="Underline spelling mistakes" checked={pref !== 'off'} onChange={(e) => put({ spell_langs: e.currentTarget.checked ? '' : 'off' })} />
      </Box>
      {pref !== 'off' && (
        <Box px={16} pb={14}>
          <MultiSelect
            label="Languages"
            searchable
            hidePickedOptions
            placeholder="Add a language"
            nothingFoundMessage="Not available"
            maxDropdownHeight={280}
            data={ALL.map((value) => ({ value, label: LANGUAGES[value]!.name }))}
            value={active}
            onChange={(next) => put({ spell_langs: next.join(',') || 'off' })}
          />
          <Group gap={8} mt={10}>
            <Button size="compact-sm" variant="default" disabled={active.length === ALL.length} onClick={() => put({ spell_langs: ALL.join(',') })}>Select all</Button>
            {pref !== '' && <Button size="compact-sm" variant="default" onClick={() => put({ spell_langs: '' })}>Same as my system</Button>}
          </Group>
          <Text size="xs" c="dimmed" mt={8}>
            {active.length > 8
              ? 'With this many languages more mistakes are missed, because a word is right when any of them knows it. The first check also takes a few seconds and more memory.'
              : 'Choose every language you write in. A word is right when one of them knows it.'}
          </Text>
          {words.length > 0 && (
            <>
              <Text size="sm" fw={600} mt={16} mb={8}>Your dictionary</Text>
              <Group gap={6}>
                {words.map((w) => (
                  <Button key={w} size="compact-sm" variant="default" title="Remove" onClick={() => put({ spell_words: words.filter((x) => x !== w) })}>{w} ×</Button>
                ))}
              </Group>
            </>
          )}
        </Box>
      )}
    </RowGroup>
  );
}

export function AiSettingsPage({ Page }: { Page: PageComp }) {
  const [poll, setPoll] = useState(false);
  const { data: ai, error } = useAi(poll);
  const qc = useQueryClient();
  const busy = !!ai?.enabled && ai.prefs.semantic && ai.can_embed && (!ai.index.total || ai.index.done < ai.index.total);
  useEffect(() => setPoll(busy), [busy]);
  const change = async (body: object) => void qc.setQueryData(['ai'], await api.put<AiSettings>('/ai/settings', body));
  return (
    <Page title="Assistant & spelling">
      <SpellingSettings />
      {error && !ai && <Text c="red" size="sm" px={4}>{(error as Error).message}</Text>}
      {ai && (
        <>
          <RowGroup title="AI assistant" footer="Finds and explains mail, summarizes and helps you write. When you use it, the mails it needs are sent to the model you choose. A model on your own computer keeps them at home.">
            <Box className="pm-settings-switch">
              <Switch size="md" label="Use the assistant" checked={ai.enabled} onChange={(e) => void change({ enabled: e.currentTarget.checked }).catch(fail)} />
            </Box>
          </RowGroup>
          {ai.enabled && <Assistant ai={ai} change={change} />}
          {ai.admin && <ServerSettings admin={ai.admin} onSaved={(s) => qc.setQueryData(['ai'], s)} />}
        </>
      )}
    </Page>
  );
}
