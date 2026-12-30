import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from 'react';
import { useNavigate } from 'react-router';
import { Button, Loader, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import {
  IconAddressBook, IconAlertCircle, IconArrowUp, IconCalendar, IconCheck, IconChevronRight, IconCopy, IconInbox, IconMail, IconNotebook, IconPencil,
  IconPlayerStopFilled, IconSearch, IconSparkles, IconX, type Icon,
} from '@tabler/icons-react';
import { api, type Detail } from '../../lib/api';
import { apply, stream, useAi, type Item, type MailRef } from '../../lib/ai';
import { useCompose } from '../Compose';
import { Markdown } from '../Markdown';
import { EmptyState } from '../ui';
import './ai.css';

type Tool = Extract<Item, { kind: 'tool' }>;

const TOOLS: Record<string, { icon: Icon; label: string; about?: string }> = {
  list_accounts: { icon: IconInbox, label: 'Looked at your mailboxes' },
  search_mail: { icon: IconSearch, label: 'Searched mail', about: 'query' },
  list_messages: { icon: IconInbox, label: 'Looked through a folder', about: 'folder' },
  read_message: { icon: IconMail, label: 'Read a mail' },
  read_thread: { icon: IconMail, label: 'Read a conversation' },
  draft_email: { icon: IconPencil, label: 'Wrote a draft' },
  search_notes: { icon: IconNotebook, label: 'Searched notes', about: 'query' },
  read_note: { icon: IconNotebook, label: 'Read a note' },
  list_events: { icon: IconCalendar, label: 'Looked at the calendar' },
  search_contacts: { icon: IconAddressBook, label: 'Searched contacts', about: 'query' },
  mail_action: { icon: IconMail, label: 'Changed mails', about: 'action' },
  create_event: { icon: IconCalendar, label: 'Created an event', about: 'title' },
};

const IDEAS = ['What came in today that needs an answer?', 'Summarize my unread mail', 'What is on my calendar this week?', 'Write a mail to…'];
const MAIL_IDEAS = ['Summarize this', 'What do I have to do?', 'Write a friendly reply', 'Explain this in simple words'];

const str = (v: unknown) => (typeof v === 'string' ? v : '');
const list = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : typeof v === 'string' && v ? [v] : []);

function pretty(json: string) {
  try {
    return JSON.stringify(JSON.parse(json), null, 2);
  } catch {
    return json; // cut off
  }
}

function ToolCall({ item }: { item: Tool }) {
  const t = TOOLS[item.name] ?? { icon: IconSparkles, label: item.name };
  const about = t.about && str(item.args[t.about]);
  return (
    <details className="pm-ai-tool" data-status={item.status}>
      <summary>
        {item.status === 'running' ? <Loader size={14} /> : <t.icon size={15} stroke={1.7} />}
        <span className="pm-ai-tool-name">
          {t.label}
          {about ? <span> · {about}</span> : null}
        </span>
        {item.status === 'error' && <IconAlertCircle size={15} stroke={1.8} aria-label="Failed" />}
        {item.status === 'declined' && <span>declined</span>}
        <IconChevronRight size={14} className="pm-ai-tool-more" />
      </summary>
      <pre>{JSON.stringify(item.args, null, 2)}</pre>
      {item.result && <pre>{pretty(item.result)}</pre>}
    </details>
  );
}

/** A mail the assistant wrote. Sending is up to the person. */
function Draft({ item, onOpen }: { item: Tool; onOpen?: () => void }) {
  const compose = useCompose();
  const [busy, setBusy] = useState(false);
  const { args } = item;
  const to = list(args.to);
  const reply = args.reply_to as Partial<MailRef> | undefined;
  const body = str(args.body);
  const open = async () => {
    setBusy(true);
    try {
      const own = { to: to.length ? to : undefined, cc: list(args.cc), subject: str(args.subject) || undefined, bodyText: body };
      if (reply?.uid && reply.account_id) {
        const folder = reply.folder || 'INBOX';
        const id = Number(reply.account_id);
        const message = await api.get<Detail>(`/accounts/${id}/messages/${Number(reply.uid)}?folder=${encodeURIComponent(folder)}&mark_seen=false`);
        compose({ mode: 'reply', accountId: id, folder, message, ...own });
      } else {
        compose({ mode: 'new', ...own });
      }
      onOpen?.();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="pm-ai-card">
      <div className="pm-ai-card-head">
        <IconPencil size={15} stroke={1.7} /> {reply?.uid ? 'Draft of a reply' : 'Draft'}
      </div>
      {to.length > 0 && <div className="pm-ai-field">To: {to.join(', ')}</div>}
      {str(args.subject) && <div className="pm-ai-field">Subject: {str(args.subject)}</div>}
      <div className="pm-ai-draft">{body}</div>
      <div className="pm-ai-card-actions">
        <Button size="compact-md" loading={busy} onClick={open}>
          Open in editor
        </Button>
        <Button size="compact-md" variant="subtle" onClick={() => void navigator.clipboard.writeText(body).then(() => notifications.show({ message: 'Copied' }))}>
          Copy
        </Button>
      </div>
    </div>
  );
}

/** Links to mails stay in the app. */
function useLinks(onLeave?: () => void) {
  const navigate = useNavigate();
  return (e: MouseEvent) => {
    const href = (e.target as Element).closest('a')?.getAttribute('href');
    if (!href?.startsWith('/') || href.startsWith('//') || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    navigate(href);
    onLeave?.();
  };
}

export function Chat({
  chatId,
  onChat,
  mail,
  onLeave,
}: {
  chatId: number | null;
  onChat: (id: number) => void;
  /** the mail the questions are about */
  mail?: MailRef;
  /** the conversation led somewhere else in the app */
  onLeave?: () => void;
}) {
  const { data: ai } = useAi();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const [items, setItems] = useState<Item[]>([]);
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [answers, setAnswers] = useState<Record<string, boolean>>({});
  const [loading, setLoading] = useState(false);
  const abort = useRef<AbortController | null>(null);
  const shown = useRef<number | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const links = useLinks(onLeave);

  useEffect(() => {
    if (chatId === shown.current) return;
    abort.current?.abort();
    shown.current = chatId;
    setItems([]);
    setError('');
    setAnswers({});
    stick.current = true;
    if (chatId === null) return;
    let gone = false;
    setLoading(true);
    api
      .get<{ items: Item[] }>(`/ai/chats/${chatId}`)
      .then((c) => !gone && setItems(c.items))
      .catch((e: Error) => !gone && setError(e.message))
      .finally(() => !gone && setLoading(false));
    return () => {
      gone = true;
    };
  }, [chatId]);

  // leaving stops it, what was written so far is kept
  useEffect(() => () => abort.current?.abort(), []);

  useLayoutEffect(() => {
    if (stick.current) box.current?.scrollTo({ top: box.current.scrollHeight });
  }, [items, error, busy]);

  const run = async (path: string, body: unknown) => {
    const c = new AbortController();
    abort.current = c;
    stick.current = true;
    setBusy(true);
    setError('');
    try {
      await stream(path, body, c.signal, (e) => {
        if (c.signal.aborted) return;
        if (e.type === 'chat') {
          shown.current = e.id;
          onChat(e.id);
        } else if (e.type === 'error') setError(e.message);
        else setItems((cur) => apply(cur, e));
      });
    } catch (e) {
      if (!c.signal.aborted) setError((e as Error).message);
    } finally {
      if (abort.current === c) {
        abort.current = null;
        setBusy(false);
        setItems((cur) => cur.map((i) => (i.kind === 'tool' && i.status === 'running' ? { ...i, status: 'error' } : i)));
      }
      void qc.invalidateQueries({ queryKey: ['ai-chats'] });
    }
  };

  const send = (question = text) => {
    const q = question.trim();
    if (!q || busy) return;
    setText('');
    setAnswers({});
    setItems((cur) => [...cur.map((i) => (i.kind === 'tool' && i.status === 'ask' ? { ...i, status: 'declined' as const } : i)), { kind: 'user', text: q }]);
    const id = shown.current;
    void run(id ? `/ai/chats/${id}` : '/ai/chats', { text: q, mail, now: new Date().toString() });
  };

  const asks = items.filter((i): i is Tool => i.kind === 'tool' && i.status === 'ask');
  const decide = (id: string, yes: boolean) => {
    const next = { ...answers, [id]: yes };
    setAnswers(next);
    // all of them go together
    if (asks.some((a) => !(a.id in next))) return;
    setAnswers({});
    setItems((cur) => cur.map((i) => (i.kind === 'tool' && i.status === 'ask' ? { ...i, status: next[i.id] ? 'running' : 'declined' } : i)));
    void run(`/ai/chats/${shown.current}/decide`, { answers: next }).then(() => {
      void qc.invalidateQueries({ queryKey: ['messages'] });
      void qc.invalidateQueries({ queryKey: ['folders'] });
      void qc.invalidateQueries({ queryKey: ['events'] });
    });
  };

  if (ai && !ai.ready) {
    return (
      <EmptyState
        icon={<IconSparkles size={28} stroke={1.6} />}
        title="Set up the assistant"
        text={ai.enabled ? (ai.problem ?? undefined) : 'Use your own key for OpenAI, Anthropic and others, or a model on your own computer.'}
        action={
          <Button
            onClick={() => {
              navigate('/settings/ai');
              onLeave?.();
            }}
          >
            Open settings
          </Button>
        }
      />
    );
  }

  const last = items[items.length - 1];
  const canMail = !!ai?.prefs.tools.includes('mail');
  return (
    <div className="pm-ai-chat">
      <div
        className="pm-ai-items pm-scroll"
        ref={box}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
        }}
      >
        {!items.length && !loading && !error && (
          <div className="pm-ai-start">
            <IconSparkles size={26} stroke={1.5} />
            <p>{mail ? 'Ask about this mail' : 'Ask about your mail, or have one written'}</p>
            <div className="pm-ai-ideas">
              {(mail && canMail ? MAIL_IDEAS : IDEAS).map((idea) => (
                <button key={idea} type="button" onClick={() => (idea.endsWith('…') ? setText(idea.slice(0, -1) + ' ') : send(idea))}>
                  {idea}
                </button>
              ))}
            </div>
          </div>
        )}
        {loading && <Loader size={20} mx="auto" my={40} />}
        {items.map((i, n) => {
          if (i.kind === 'user') return <div key={n} className="pm-ai-user">{i.text}</div>;
          if (i.kind === 'text')
            return (
              <div key={n} className="pm-ai-text" onClick={links}>
                <Markdown source={i.text} force />
                {!(busy && n === items.length - 1) && (
                  <button type="button" className="pm-ai-copy" aria-label="Copy" title="Copy" onClick={() => void navigator.clipboard.writeText(i.text).then(() => notifications.show({ message: 'Copied' }))}>
                    <IconCopy size={14} stroke={1.7} />
                  </button>
                )}
              </div>
            );
          if (i.status === 'ask')
            return (
              <div key={n} className="pm-ai-card" data-ask>
                <div className="pm-ai-card-head">{i.title}</div>
                {i.lines?.map((l, k) => <div key={k} className="pm-ai-field">{l}</div>)}
                <div className="pm-ai-card-actions">
                  {i.id in answers ? (
                    <span className="pm-ai-field">{answers[i.id] ? 'Yes' : 'No'}</span>
                  ) : (
                    <>
                      <Button size="compact-md" leftSection={<IconCheck size={15} />} disabled={busy} onClick={() => decide(i.id, true)}>Yes</Button>
                      <Button size="compact-md" variant="default" leftSection={<IconX size={15} />} disabled={busy} onClick={() => decide(i.id, false)}>No</Button>
                    </>
                  )}
                </div>
              </div>
            );
          if (i.name === 'draft_email' && i.status === 'done') return <Draft key={n} item={i} onOpen={onLeave} />;
          return <ToolCall key={n} item={i} />;
        })}
        {busy && last?.kind !== 'text' && !(last?.kind === 'tool' && last.status === 'running') && <div className="pm-ai-wait" aria-label="Thinking"><i /><i /><i /></div>}
        {error && (
          <div className="pm-ai-error" role="alert">
            <IconAlertCircle size={16} stroke={1.8} /> {error}
          </div>
        )}
      </div>
      <form
        className="pm-ai-input"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <Textarea
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send();
            }
          }}
          placeholder={mail ? 'Ask about this mail…' : 'Ask anything…'}
          aria-label="Message to the assistant"
          autosize
          minRows={1}
          maxRows={8}
          variant="unstyled"
        />
        {busy ? (
          <button type="button" className="pm-ai-send" aria-label="Stop" title="Stop" onClick={() => abort.current?.abort()}>
            <IconPlayerStopFilled size={16} />
          </button>
        ) : (
          <button type="submit" className="pm-ai-send" aria-label="Send" disabled={!text.trim()}>
            <IconArrowUp size={18} stroke={2.2} />
          </button>
        )}
      </form>
      <div className="pm-ai-note">AI can be wrong. Check what matters.</div>
    </div>
  );
}
