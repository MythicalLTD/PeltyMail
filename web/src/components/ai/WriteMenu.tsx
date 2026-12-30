import { useState } from 'react';
import { Button, Group, Menu, Stack, Text, Textarea } from '@mantine/core';
import type { Editor } from '@tiptap/react';
import { IconSparkles } from '@tabler/icons-react';
import { api } from '../../lib/api';
import { useAi } from '../../lib/ai';
import { escapeHtml } from '../../lib/format';
import { Sheet } from '../ui';
import './ai.css';

type Action = 'write' | 'fix' | 'shorten' | 'expand' | 'tone' | 'translate';
interface Job {
  action: Action;
  prompt: string;
  title: string;
}

const LANGUAGES = ['English', 'Deutsch', 'Română', 'Français', 'Español', 'Italiano'];

/** What the person wrote: the selection, or everything above a quoted or forwarded mail. */
function ownRange(editor: Editor): { from: number; to: number } {
  const { from, to, empty } = editor.state.selection;
  if (!empty) return { from, to };
  let end = editor.state.doc.content.size;
  let before: { pos: number; text: string } | null = null;
  let found = false;
  editor.state.doc.forEach((node, pos) => {
    if (found) return;
    if (node.type.name === 'blockquote') {
      end = before && before.text.trim().endsWith(':') ? before.pos : pos;
      found = true;
    } else if (node.textContent.startsWith('---------- Forwarded message')) {
      end = pos;
      found = true;
    }
    before = { pos, text: node.textContent };
  });
  return { from: 0, to: end };
}

const textOf = (editor: Editor, r: { from: number; to: number }) => editor.state.doc.textBetween(r.from, r.to, '\n', '\n').trim();

const toHtml = (text: string) =>
  text
    .split(/\n{2,}/)
    .map((p) => `<p>${escapeHtml(p).split('\n').join('<br>')}</p>`)
    .join('<p></p>');

/** Help with writing. Nothing changes in the mail before the person has seen it. */
export function WriteMenu({ editor, subject, context, secret, size = 18 }: { editor: Editor | null; subject: string; context?: string; secret: boolean; size?: number }) {
  const { data: ai } = useAi();
  const [job, setJob] = useState<Job | null>(null);
  const [range, setRange] = useState({ from: 0, to: 0 });
  const [prompt, setPrompt] = useState('');
  const [result, setResult] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const ask = async (j: Job, r = range) => {
    if (!editor) return;
    setBusy(true);
    setError('');
    try {
      const a = await api.post<{ text: string }>('/ai/complete', { action: j.action, prompt: j.prompt, text: textOf(editor, r), subject, context: j.action === 'write' ? (context ?? '') : '' });
      setResult(a.text);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  const start = (action: Action, title: string, p = '') => {
    if (!editor) return;
    const r = ownRange(editor);
    const j = { action, title, prompt: p };
    setRange(r);
    setJob(j);
    setResult('');
    setError('');
    if (action !== 'write') void ask(j, r);
  };
  const use = () => {
    if (!editor || !result.trim()) return;
    const inside = range.from > 0;
    // part of a paragraph stays part of it
    const oneLine = inside && !result.trim().includes('\n');
    editor.chain().focus().insertContentAt(range, oneLine ? escapeHtml(result.trim()) : toHtml(result.trim())).run();
    setJob(null);
    setPrompt('');
  };

  const empty = !editor || !textOf(editor, ownRange(editor));
  return (
    <>
      <Menu position="top-start" width={240}>
        <Menu.Target>
          <button type="button" className="pm-compose-icon" aria-label="Write with AI" title="Write with AI">
            <IconSparkles size={size} stroke={1.75} />
          </button>
        </Menu.Target>
        <Menu.Dropdown className="pm-reader-menu">
          {secret ? (
            <Menu.Label>Not for encrypted mail: the text would leave your server.</Menu.Label>
          ) : ai && !ai.ready ? (
            <Menu.Label>Set up the assistant first, under Settings → Assistant &amp; spelling.</Menu.Label>
          ) : (
            <>
              <Menu.Item onClick={() => start('write', 'Write with AI')}>{context ? 'Write a reply…' : 'Write for me…'}</Menu.Item>
              <Menu.Divider />
              <Menu.Item disabled={empty} onClick={() => start('fix', 'Corrected')}>Correct mistakes</Menu.Item>
              <Menu.Item disabled={empty} onClick={() => start('shorten', 'Shorter')}>Make it shorter</Menu.Item>
              <Menu.Item disabled={empty} onClick={() => start('expand', 'Longer')}>Make it longer</Menu.Item>
              <Menu.Item disabled={empty} onClick={() => start('tone', 'More formal', 'more formal and polite')}>More formal</Menu.Item>
              <Menu.Item disabled={empty} onClick={() => start('tone', 'Friendlier', 'warmer and friendlier')}>Friendlier</Menu.Item>
              <Menu.Sub>
                <Menu.Sub.Target>
                  <Menu.Sub.Item disabled={empty}>Translate</Menu.Sub.Item>
                </Menu.Sub.Target>
                <Menu.Sub.Dropdown>
                  {LANGUAGES.map((l) => <Menu.Item key={l} onClick={() => start('translate', l, l)}>{l}</Menu.Item>)}
                </Menu.Sub.Dropdown>
              </Menu.Sub>
            </>
          )}
        </Menu.Dropdown>
      </Menu>
      <Sheet opened={!!job} onClose={() => setJob(null)} title={job?.title} width={560}>
        <Stack gap="sm">
          {job?.action === 'write' && (
            <Textarea
              label="What should it say?"
              placeholder={context ? 'Yes, Tuesday works. Ask whether they need the invoice.' : 'Ask the landlord to repair the heating, it has been cold for a week'}
              value={prompt}
              onChange={(e) => setPrompt(e.currentTarget.value)}
              autosize
              minRows={2}
              maxRows={6}
              data-autofocus
            />
          )}
          {error && <Text size="sm" c="red">{error}</Text>}
          {busy && !result ? <div className="pm-ai-lines"><i /><i /><i /></div> : null}
          {result && <Textarea label={job?.action === 'write' ? 'Text' : undefined} aria-label="Text" value={result} onChange={(e) => setResult(e.currentTarget.value)} autosize minRows={4} maxRows={16} />}
          <Group justify="flex-end" gap="xs">
            {(job?.action === 'write' || result || error) && (
              <Button variant={result ? 'default' : 'filled'} loading={busy} disabled={job?.action === 'write' && !prompt.trim()} onClick={() => job && void ask({ ...job, prompt: job.action === 'write' ? prompt : job.prompt })}>
                {result || error ? 'Try again' : 'Write'}
              </Button>
            )}
            {result && <Button disabled={busy} onClick={use}>{textOf(editor!, range) ? 'Replace my text' : 'Use this'}</Button>}
          </Group>
        </Stack>
      </Sheet>
    </>
  );
}
