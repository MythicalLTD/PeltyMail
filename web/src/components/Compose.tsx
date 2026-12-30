import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { Button, Checkbox, FileButton, Group, Menu, Stack, TagsInput, Text, TextInput, UnstyledButton } from '@mantine/core';
import { useHotkeys, useMediaQuery } from '@mantine/hooks';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { RichTextEditor } from '@mantine/tiptap';
import { useEditor } from '@tiptap/react';
import { IconRepeat, IconAlarm, IconArrowUp, IconCheck, IconChevronDown, IconClock, IconDots, IconLock, IconPencil, IconPencilPlus, IconPaperclip, IconTemplate, IconTrash, IconUsers, IconX } from '@tabler/icons-react';
import { stripHtml, useTemplates } from '../hooks/automation';
import { api, type ContactInfo, type Detail, type Identity, type SendInput } from '../lib/api';
import { composeOrigin, enterCompose, leaveCompose, type Leave } from '../lib/composeMotion';
import { addrFull, escapeHtml, fullDate, htmlToText, humanSize } from '../lib/format';
import { cleanText } from '../lib/privacy';
import { keys, useAccounts, useContacts, useIdentities, useMe, usePrefs } from '../hooks/data';
import { buildPgpMimeEncrypted, encryptText, loadLocalKey, signAndEncrypt, signText } from '../lib/pgp';
import { mailMerge } from '../lib/suiteExtras';
import { cleanPaste, insertPictures, mailExtensions, mailHtml, pastedFiles, signatureBlock, speaksOfAttachment, withoutSignature } from '../lib/richText';
import { FormatMenu, PictureButton, SignatureField, SignatureView, TableTools } from './RichText';
import { useSmimeCerts } from './Smime';
import { useSpelling } from './SpellMenu';
import { WriteMenu } from './ai/WriteMenu';
import { Spelling } from '../lib/spell/extension';
import { ListRow, Sheet, SuccessCheck, IdentityMark } from './ui';

import { useLocalDirectory } from './OabSync';
import { recipientSuggestions } from '../lib/recipientSuggestions';

function RecipientInput({ contacts, directory, ...props }: { contacts: ContactInfo[]; directory: [string, string][]; value: string[]; onChange: (v: string[]) => void; label: string }) {
  const [query, setQuery] = useState('');
  const data = useMemo(() => recipientSuggestions(query, contacts, directory), [query, contacts, directory]);
  return <TagsInput value={props.value} onChange={props.onChange} aria-label={props.label} style={{ flex: 1 }}
    searchValue={query} onSearchChange={setQuery} splitChars={[',', ';', ' ']} acceptValueOnBlur
    variant="unstyled" data={data} limit={6} comboboxProps={{ withinPortal: true, zIndex: 3000 }} />;
}

const MERGE_CAP = 50;

type Mode = 'new' | 'reply' | 'replyAll' | 'forward' | 'draft' | 'restore';

export interface ComposeOptions {
  mode: Mode;
  accountId?: number;
  folder?: string;
  /** reply/forward source, or the draft being continued */
  message?: Detail;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  /** Prefill for share-target / mail-merge starters */
  subject?: string;
  bodyHtml?: string;
  bodyText?: string;
  attachments?: FileItem[];
  /** 'restore': content returned by "Undo send" */
  restore?: SendInput;
}

interface FileItem {
  filename: string;
  content_type: string;
  data: string; // base64
  size: number;
}

const Ctx = createContext<(o: ComposeOptions) => void>(() => {});
export const useCompose = () => useContext(Ctx);

export function ComposeProvider({ children }: { children: React.ReactNode }) {
  const [opts, setOpts] = useState<ComposeOptions | null>(null);
  const [key, setKey] = useState(0);
  const open = useCallback((o: ComposeOptions) => {
    setOpts(o);
    setKey((k) => k + 1);
  }, []);
  return (
    <Ctx.Provider value={open}>
      {children}
      {opts && <ComposeModal key={key} opts={opts} onClose={() => setOpts((cur) => (cur === opts ? null : cur))} reopen={open} />}
    </Ctx.Provider>
  );
}

/** Splits pasted lists like "a@x.com, b@y.com;" into clean, unique recipients. */
const cleanRecipients = (values: string[]) => {
  const out: string[] = [];
  for (const v of values) {
    // keep "Name <addr>" together, split plain lists on , ; and whitespace
    const parts = /<[^>]+>/.test(v) ? v.split(/[,;](?![^<]*>)/) : v.split(/[,;\s]+/);
    for (const p of parts.map((x) => x.trim().replace(/^[,;]+|[,;]+$/g, '').trim()).filter(Boolean)) {
      if (!out.some((o) => o.toLowerCase() === p.toLowerCase())) out.push(p);
    }
  }
  return out;
};

const prefixed = (subject: string, prefix: 'Re' | 'Fwd') => {
  const s = subject || '';
  return new RegExp(`^${prefix}:`, 'i').test(s) ? s : `${prefix}: ${s}`;
};

const fileToBase64 = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(',')[1] || '');
    r.onerror = reject;
    r.readAsDataURL(blob);
  });

function quoteBlock(m: Detail, tidy: (text: string) => string) {
  const who = m.from ? escapeHtml(addrFull(m.from)) : 'someone';
  const body = tidy(m.text ?? (m.html ? htmlToText(m.html) : ''));
  const quoted = escapeHtml(body).split('\n').join('<br>');
  return `<p></p><p>On ${escapeHtml(fullDate(m.date))}, ${who} wrote:</p><blockquote><p>${quoted}</p></blockquote>`;
}

function forwardBlock(m: Detail, tidy: (text: string) => string) {
  const body = tidy(m.text ?? (m.html ? htmlToText(m.html) : ''));
  const header = [
    '---------- Forwarded message ----------',
    `From: ${m.from ? addrFull(m.from) : ''}`,
    `Date: ${fullDate(m.date)}`,
    `Subject: ${m.subject}`,
    `To: ${m.to.map(addrFull).join(', ')}`,
  ]
    .map(escapeHtml)
    .join('<br>');
  return `<p></p><p>${header}</p><p>${escapeHtml(body).split('\n').join('<br>')}</p>`;
}

const daysLabel = (d: number) => (d === 1 ? 'a day' : d % 7 === 0 ? (d === 7 ? 'a week' : `${d / 7} weeks`) : `${d} days`);

function htmlFromText(t: string) {
  return t
    .split('\n')
    .map((l) => `<p>${escapeHtml(l)}</p>`)
    .join('');
}

function base64Size(b64: string) {
  return Math.floor((b64.length * 3) / 4);
}

const pad = (n: number) => String(n).padStart(2, '0');
const toLocalInput = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

export function schedulePresets(now = new Date()) {
  const at = (days: number, h: number) => {
    const d = new Date(now);
    d.setDate(d.getDate() + days);
    d.setHours(h, 0, 0, 0);
    return d;
  };
  const list: { label: string; date: Date }[] = [];
  if (now.getHours() < 17) list.push({ label: 'Later today', date: at(0, 18) });
  list.push({ label: 'Tomorrow morning', date: at(1, 8) });
  const toMonday = ((8 - now.getDay()) % 7) || 7;
  list.push({ label: 'Monday morning', date: at(toMonday, 8) });
  return list;
}

export const whenLabel = (d: Date) =>
  d.toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

function UndoToast({ seconds, onUndo }: { seconds: number; onUndo: () => void }) {
  const [left, setLeft] = useState(seconds);
  useEffect(() => {
    const t = setInterval(() => setLeft((l) => Math.max(0, l - 1)), 1000);
    return () => clearInterval(t);
  }, []);
  return (
    <Group justify="space-between" wrap="nowrap" gap="md">
      <Text fz={15} fw={500}>
        {left > 0 ? `Sending in ${left}s` : 'Sending…'}
      </Text>
      {left > 0 && (
        <Button size="compact-md" onClick={onUndo}>
          Undo
        </Button>
      )}
    </Group>
  );
}

function ComposeModal({ opts, onClose, reopen }: { opts: ComposeOptions; onClose: () => void; reopen: (o: ComposeOptions) => void }) {
  const [origin] = useState(composeOrigin);
  const box = useRef<HTMLElement | null>(null);
  const leaving = useRef(false);
  const entered = useCallback(
    (el: HTMLElement | null) => {
      const content = el?.closest<HTMLElement>('.mantine-Modal-content, .mantine-Drawer-content');
      if (!content || content === box.current) return;
      box.current = content;
      enterCompose(content, origin);
    },
    [origin],
  );
  const leave = async (how: Leave) => {
    if (leaving.current) return;
    leaving.current = true;
    await leaveCompose(box.current, how, origin);
    onClose();
  };
  const qc = useQueryClient();
  const { data: templates = [] } = useTemplates();
  const { data: identities = [] } = useIdentities();
  const { data: accounts = [] } = useAccounts();
  const { data: contacts = [] } = useContacts();
  const { data: prefs } = usePrefs();
  const m = opts.message;
  const r = opts.restore;

  // ----- pick sender (receive-only out; catch-all *@ only for replies, not new mail)
  const isNewCompose = opts.mode === 'new' || opts.mode === 'restore';
  const sendable = useMemo(() => {
    const base = identities.filter((i) => i.can_send !== false);
    if (!isNewCompose) return base;
    // New messages should send from a real address, not invent local-parts under *@domain
    const concrete = base.filter((i) => !i.wildcard);
    return concrete.length > 0 ? concrete : base;
  }, [identities, isNewCompose]);
  const pickSendable = (wanted: Identity | undefined, accountId?: number) => {
    if (wanted && wanted.can_send !== false) {
      // Replying via catch-all: keep the wildcard so "As" is the exact received address.
      if (!isNewCompose || !wanted.wildcard) return wanted;
    }
    const same = sendable.filter((i) => !accountId || accountId < 0 || i.account_id === accountId);
    const preferAccount = wanted?.account_id ?? accountId;
    const onAccount = sendable.filter((i) => !preferAccount || preferAccount < 0 || i.account_id === preferAccount);
    return onAccount.find((i) => i.is_default) || same.find((i) => i.is_default) || onAccount[0] || same[0] || sendable.find((i) => i.is_default) || sendable[0];
  };
  const initialIdentity = useMemo<Identity | undefined>(() => {
    if (r) return pickSendable(identities.find((i) => i.id === r.identity_id));
    if (opts.mode === 'draft' && m?.from) {
      const a = m.from.address.toLowerCase();
      const match =
        identities.find((i) => !i.wildcard && i.email === a) || identities.find((i) => i.wildcard && a.endsWith(i.email.slice(1)));
      return pickSendable(match, opts.accountId);
    }
    if (m?.identity) return pickSendable(identities.find((i) => i.id === m.identity!.identity_id), opts.accountId);
    return pickSendable(undefined, opts.accountId);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [identities, sendable, m, r, opts.accountId, opts.mode]);

  const [identityId, setIdentityId] = useState<string | null>(null);
  const [localPart, setLocalPart] = useState('');
  const identity = identities.find((i) => String(i.id) === identityId);

  useEffect(() => {
    if (!identityId && initialIdentity) {
      setIdentityId(String(initialIdentity.id));
      if (initialIdentity.wildcard) {
        const addr = r?.from_address || (opts.mode === 'draft' ? m?.from?.address : m?.identity?.identity_id === initialIdentity.id ? m.identity.address : '') || '';
        setLocalPart(addr.split('@')[0] || '');
      }
    }
  }, [initialIdentity, identityId, m, r, opts.mode]);

  // ----- recipients
  const ownAddresses = useMemo(() => {
    const set = new Set(identities.filter((i) => !i.wildcard).map((i) => i.email.toLowerCase()));
    accounts.forEach((a) => set.add(a.email.toLowerCase()));
    if (m?.identity) set.add(m.identity.address.toLowerCase());
    return set;
  }, [identities, accounts, m]);

  const initial = useMemo(() => {
    // links in a quote would tell who first got them
    const tidy = prefs?.clean_links === false ? (t: string) => t : cleanText;
    if (r) return { to: r.to, cc: r.cc, bcc: r.bcc, subject: r.subject, html: r.html ? withoutSignature(r.html) : htmlFromText(r.text) };
    if (!m) {
      const html = opts.bodyHtml || (opts.bodyText ? htmlFromText(opts.bodyText) : '');
      return { to: opts.to ?? [], cc: opts.cc ?? [], bcc: opts.bcc ?? [], subject: opts.subject ?? '', html };
    }
    if (opts.mode === 'draft')
      return { to: m.to.map(addrFull), cc: m.cc.map(addrFull), bcc: m.bcc.map(addrFull), subject: m.subject, html: m.html || htmlFromText(m.text || '') };
    const replyTarget = (m.reply_to.length ? m.reply_to : m.from ? [m.from] : []).map(addrFull);
    if (opts.mode === 'reply') return { to: opts.to ?? replyTarget, cc: opts.cc ?? [], bcc: [], subject: opts.subject || prefixed(m.subject, 'Re'), html: (opts.bodyText ? htmlFromText(opts.bodyText) : '') + quoteBlock(m, tidy) };
    if (opts.mode === 'replyAll') {
      const others = [...m.to, ...m.cc].filter((a) => !ownAddresses.has(a.address.toLowerCase())).map(addrFull);
      return { to: replyTarget, cc: others.filter((o) => !replyTarget.includes(o)), bcc: [], subject: prefixed(m.subject, 'Re'), html: quoteBlock(m, tidy) };
    }
    return { to: [], cc: [], bcc: [], subject: prefixed(m.subject, 'Fwd'), html: forwardBlock(m, tidy) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [to, setTo] = useState<string[]>(initial.to);
  const [cc, setCc] = useState<string[]>(initial.cc);
  const [bcc, setBcc] = useState<string[]>(initial.bcc);
  const [showCc, setShowCc] = useState(initial.cc.length + initial.bcc.length > 0);
  const [subject, setSubject] = useState(initial.subject);
  const [files, setFiles] = useState<FileItem[]>(
    r
      ? r.attachments.map((a) => ({ filename: a.filename, content_type: a.content_type || 'application/octet-stream', data: a.data, size: base64Size(a.data) }))
      : opts.attachments
        ? opts.attachments.map((a) => ({ ...a, content_type: a.content_type || 'application/octet-stream' }))
        : [],
  );
  const [sending, setSending] = useState(false);
  const [sent, setSent] = useState<{ scheduled?: Date } | null>(null);
  const [picker, setPicker] = useState(false);
  const [mergeOpen, setMergeOpen] = useState(false);
  const [forgot, setForgot] = useState<(() => void) | null>(null);
  const [mergeIds, setMergeIds] = useState<number[]>([]);
  const [mergeFilter, setMergeFilter] = useState('');
  const [customOpen, setCustomOpen] = useState(false);
  const [remindOpen, setRemindOpen] = useState(false);
  const [remindDays, setRemindDays] = useState<number | undefined>(r?.remind_days ?? undefined);
  const [customAt, setCustomAt] = useState(() => toLocalInput(new Date(Date.now() + 3600_000)));
  const [draftId, setDraftId] = useState<string | undefined>(r?.draft_id || (opts.mode === 'draft' ? m?.draft_id || undefined : undefined));
  const [draftState, setDraftState] = useState<'idle' | 'saving' | 'saved'>('idle');
  const [edits, setEdits] = useState(0);
  // an answer to a secret message stays secret
  const wasSecret = !!r?.smime_encrypt || !!m?.smime?.encrypted;
  const [encrypt, setEncrypt] = useState(wasSecret);
  const [sign, setSign] = useState(wasSecret || !!r?.smime_sign);
  const [method, setMethod] = useState<'smime' | 'pgp' | undefined>(wasSecret || r?.smime_sign ? 'smime' : undefined);
  const { data: certs = [] } = useSmimeCerts();
  const savedVersion = useRef(0);
  const primaryTo = to[0]?.match(/[\w.+-]+@[\w.-]+\.\w+/)?.[0]?.toLowerCase() ?? '';
  const { data: features } = useQuery({
    queryKey: ['features'],
    queryFn: () => api.get<{ pgp?: boolean }>('/features'),
    staleTime: 60_000,
  });
  const { data: recipientKey } = useQuery({
    queryKey: ['pgp-lookup', primaryTo],
    queryFn: () =>
      api.get<{ email: string; armored: string } | null>(`/pgp/keys/lookup?email=${encodeURIComponent(primaryTo)}`),
    enabled: !!primaryTo && !!features?.pgp,
    staleTime: 30_000,
  });

  // threading headers survive undo/draft round trips
  const threadRef = useRef<Pick<SendInput, 'in_reply_to' | 'references' | 'reply'>>(
    r
      ? { in_reply_to: r.in_reply_to, references: r.references, reply: r.reply }
      : m && opts.mode !== 'forward' && opts.mode !== 'draft'
        ? {
            in_reply_to: m.message_id ?? undefined,
            references: [...m.references, ...(m.message_id ? [m.message_id] : [])],
            reply: opts.accountId && opts.accountId > 0 ? { account_id: opts.accountId, folder: opts.folder || 'INBOX', uid: m.uid } : undefined,
          }
        : m && opts.mode === 'draft'
          ? { in_reply_to: m.in_reply_to ?? undefined, references: m.references }
          : {},
  );

  const mobile = useMediaQuery('(max-width: 48em)', window.matchMedia('(max-width: 48em)').matches);
  const keyboard = useKeyboardInset(!!mobile);
  // The phone's bars float over the text: keep the line being typed clear of them (and of the keyboard).
  const clear = useRef({ top: 5, right: 5, bottom: 5, left: 5 });
  clear.current.top = mobile ? 80 : 5;
  clear.current.bottom = mobile ? 72 + keyboard : 5;

  // the newest version of the function: the editor keeps the first one it gets
  const takeFiles = useRef<(files: File[], pos?: number) => void>(() => {});
  const { checker, pick: pickMistake, again: checkSpelling, menu: spellMenu } = useSpelling();
  const editor = useEditor({
    editorProps: {
      scrollThreshold: clear.current,
      scrollMargin: clear.current,
      transformPastedHTML: (h) => cleanPaste(h),
      handlePaste: (_, e) => {
        const list = pastedFiles(e.clipboardData);
        if (list.length) takeFiles.current(list);
        return list.length > 0;
      },
      handleDrop: (view, e, _slice, moved) => {
        const list = moved ? [] : [...(e.dataTransfer?.files ?? [])];
        if (!list.length) return false;
        e.preventDefault();
        takeFiles.current(list, view.posAtCoords({ left: e.clientX, top: e.clientY })?.pos);
        return true;
      },
    },
    extensions: [...mailExtensions('Write your message…'), Spelling.configure({ checker: () => checker.current, onPick: (x) => pickMistake.current(x) })],
    content: initial.html,
    shouldRerenderOnTransaction: true,
    autofocus: opts.mode === 'new' ? false : 'start',
    onUpdate: () => setEdits((e) => e + 1),
  });

  checkSpelling(editor);

  // forward or go on with a draft: bring the attachments along
  const [fetching, setFetching] = useState(() => (opts.mode === 'forward' || opts.mode === 'draft') && !!opts.accountId && !!m?.attachments.some((x) => !x.inline));
  useEffect(() => {
    if ((opts.mode !== 'forward' && opts.mode !== 'draft') || !m || !opts.accountId) return;
    let cancelled = false;
    (async () => {
      const items: FileItem[] = [];
      for (const a of m.attachments.filter((x) => !x.inline)) {
        const res = await fetch(`/api/accounts/${opts.accountId}/messages/${m.uid}/attachments/${a.index}?folder=${encodeURIComponent(opts.folder || 'INBOX')}`).catch(() => null);
        if (!res?.ok) {
          if (!cancelled) notifications.show({ color: 'red', message: `“${a.filename}” could not be loaded. Attach it again.` });
          continue;
        }
        items.push({ filename: a.filename, content_type: a.content_type, data: await fileToBase64(await res.blob()), size: a.size });
      }
      if (cancelled) return;
      if (items.length) setFiles((f) => [...items, ...f]);
      setFetching(false);
    })();
    return () => {
      cancelled = true;
    };
  }, [opts.mode, m, opts.accountId, opts.folder]);

  // every field change counts as an edit (for draft autosave)
  const firstRender = useRef(true);
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    setEdits((e) => e + 1);
  }, [to, cc, bcc, subject, identityId, localPart, files, encrypt]);

  const LIMIT = 25 * 1024 * 1024;
  const used = () => files.reduce((s, f) => s + f.size, 0) + (editor?.getHTML().length ?? 0) * 0.75;
  const tooBig = () => notifications.show({ message: 'Attachments and pictures are limited to 25 MB in total.' });
  const addFiles = async (list: File[]) => {
    if (used() + list.reduce((s, f) => s + f.size, 0) > LIMIT) {
      tooBig();
      return;
    }
    const items = await Promise.all(
      list.map(async (f) => ({ filename: f.name, content_type: f.type || 'application/octet-stream', data: await fileToBase64(f), size: f.size })),
    );
    setFiles((cur) => [...cur, ...items]);
  };
  const addPictures = async (list: File[], pos?: number) => {
    if (!editor || !list.length) return;
    const { failed, full } = await insertPictures(editor, list, { pos, room: LIMIT - used() });
    if (full) tooBig();
    // for example HEIC photos outside Safari
    if (failed.length) await addFiles(failed);
  };
  takeFiles.current = (list, pos) => {
    const rest = list.filter((f) => !f.type.startsWith('image/'));
    void addPictures(list.filter((f) => f.type.startsWith('image/')), pos);
    if (rest.length) void addFiles(rest);
  };

  const fromAddress = identity?.wildcard ? `${localPart.trim()}@${identity.email.slice(2)}` : identity?.email;

  const ownCert = certs.find((c) => c.own && !c.expired && !!fromAddress && c.emails.includes(fromAddress.toLowerCase()));
  const pgpOn = features?.pgp !== false;
  const smime = method === 'smime' || (method === undefined && !!ownCert);
  const canProtect = pgpOn || smime;
  const both = pgpOn && !!ownCert;
  const switchMethod = () => setMethod(smime ? 'pgp' : 'smime');

  const buildBody = (forDraft = false): SendInput | null => {
    if (!identity) return null;
    const html = mailHtml(editor?.getHTML() ?? '');
    const sig = signatureBlock(forDraft ? '' : (identity.signature ?? ''));
    const fullHtml = html + sig.html;
    const text = htmlToText(html) + sig.text;
    return {
      identity_id: identity.id,
      from_address: identity.wildcard && localPart.trim() ? fromAddress : undefined,
      to,
      cc,
      bcc,
      subject,
      text,
      html: fullHtml,
      attachments: files.map(({ filename, content_type, data }) => ({ filename, content_type, data })),
      draft_id: draftId,
      remind_days: forDraft ? undefined : remindDays,
      smime_sign: smime && sign,
      smime_encrypt: smime && encrypt,
      ...threadRef.current,
    };
  };

  const isEmpty = () => !subject.trim() && to.length === 0 && !(editor?.getText() ?? '').trim() && !/<(img|table)\b/.test(editor?.getHTML() ?? '') && files.length === 0;

  const saveDraft = async () => {
    const body = buildBody(true);
    // while the old attachments load, saving would lose them
    if (!body || fetching || isEmpty()) return;
    const version = edits;
    setDraftState('saving');
    try {
      const res = await api.post<{ draft_id: string }>('/drafts', body);
      setDraftId(res.draft_id);
      savedVersion.current = version;
      setDraftState('saved');
    } catch (e) {
      const { isOfflineError, enqueueCompose } = await import('../lib/offline');
      if (isOfflineError(e)) {
        await enqueueCompose('draft', body);
        savedVersion.current = version;
        setDraftState('saved');
        return;
      }
      setDraftState('idle');
    }
  };

  // autosave 2.5 s after the last edit
  useEffect(() => {
    if (sent || edits === 0 || edits === savedVersion.current) return;
    const t = setTimeout(saveDraft, 2500);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [edits, sent, fetching]);

  const close = async () => {
    if (leaving.current) return;
    // the draft is on its way before the window goes, so closing never waits for the server
    const saving = !sent && !fetching && edits !== savedVersion.current && !isEmpty() ? saveDraft() : null;
    void leave('close');
    if (saving) {
      await saving;
      notifications.show({ message: 'Saved to Drafts' });
    }
  };

  const discard = async () => {
    if (leaving.current) return;
    void leave('discard');
    if (draftId && identity) {
      await api.del(`/drafts/${draftId}?account_id=${identity.account_id}`).catch(() => {});
      qc.invalidateQueries({ queryKey: ['messages'] });
    }
  };

  const forgotten = () => files.length === 0 && speaksOfAttachment(editor?.getHTML() ?? '', opts.mode === 'new' ? subject : '');

  const send = async (at?: Date, sure = false) => {
    if (!identity) return notifications.show({ message: 'Choose who to send from.' });
    if (identity.wildcard && !localPart.trim()) return notifications.show({ message: 'Type the address to send from.' });
    if (to.length + cc.length + bcc.length === 0) return notifications.show({ message: 'Add at least one recipient.' });
    if (at && at.getTime() < Date.now() + 60_000) return notifications.show({ message: 'Pick a time at least a minute from now.' });
    if (smime && encrypt && bcc.length > 0) {
      return notifications.show({ message: 'An encrypted message shows for whom it was encrypted. Remove the Bcc recipients first.' });
    }
    if (!smime && encrypt && !recipientKey?.armored) {
      return notifications.show({ message: 'No public key for the first To recipient. Save their key under Encryption, or turn Encrypt off.' });
    }
    if (!smime && (encrypt || sign) && !loadLocalKey()) {
      return notifications.show({ message: 'Create a PGP key under Settings → Encryption first.' });
    }
    // PGP here covers the text only: never leave something out without a word
    if (!smime && (encrypt || sign) && ((encrypt && files.length > 0) || /<img\b/.test(editor?.getHTML() ?? ''))) {
      return notifications.show({ message: `PGP protects only text here. Remove the ${encrypt && files.length > 0 ? 'attachments' : 'pictures'}, or use S/MIME.` });
    }
    if (fetching) return notifications.show({ message: 'The attachments are still loading. Try again in a moment.' });
    if (!sure && forgotten()) return setForgot(() => () => void send(at, true));
    const body = buildBody()!;
    if (!smime && (encrypt || sign)) {
      try {
        const plain = body.text;
        if (encrypt && recipientKey?.armored) {
          const armored = sign
            ? await signAndEncrypt(plain, recipientKey.armored)
            : await encryptText(plain, recipientKey.armored);
          const mime = buildPgpMimeEncrypted(armored);
          body.text = 'This message is OpenPGP/MIME encrypted.';
          body.html = undefined;
          body.attachments = [];
          body.mime_content_type = mime.contentType;
          body.mime_body = mime.body;
        } else if (sign) {
          body.text = await signText(plain);
          body.html = undefined;
          body.mime_content_type = undefined;
          body.mime_body = undefined;
        }
      } catch (e) {
        return notifications.show({ color: 'red', message: (e as Error).message || 'OpenPGP failed' });
      }
    }
    if (at) body.send_at = Math.floor(at.getTime() / 1000);
    setSending(true);
    try {
      const res = await api.post<{ queued?: number; scheduled?: boolean; undo_seconds?: number }>('/send', body);
      savedVersion.current = edits;
      if ('vibrate' in navigator) navigator.vibrate?.(12);
      if (res.queued && !res.scheduled) {
        const nid = `undo-${res.queued}`;
        await leave('send');
        notifications.show({
          id: nid,
          withCloseButton: false,
          autoClose: (res.undo_seconds ?? 10) * 1000 + 800,
          message: (
            <UndoToast
              seconds={res.undo_seconds ?? 10}
              onUndo={async () => {
                notifications.hide(nid);
                try {
                  const back = await api.del<{ message: SendInput }>(`/outbox/${res.queued}`);
                  reopen({ mode: 'restore', restore: back.message, accountId: opts.accountId, folder: opts.folder });
                } catch (e) {
                  notifications.show({ message: (e as Error).message });
                }
              }}
            />
          ),
        });
        setTimeout(() => qc.invalidateQueries({ queryKey: ['messages'] }), ((res.undo_seconds ?? 10) + 3) * 1000);
        return;
      }
      qc.invalidateQueries({ queryKey: ['messages'] });
      qc.invalidateQueries({ queryKey: ['outbox'] });
      setSent({ scheduled: res.scheduled ? at : undefined });
      setTimeout(() => void leave('close'), 1500);
    } catch (e) {
      const { isOfflineError, enqueueCompose } = await import('../lib/offline');
      if (isOfflineError(e) && !at) {
        await enqueueCompose('send', body);
        savedVersion.current = edits;
        notifications.show({ message: 'Will send when online' });
        void leave('send');
        return;
      }
      notifications.show({ title: 'Not sent', message: (e as Error).message, autoClose: 10000 });
    } finally {
      setSending(false);
    }
  };

  useHotkeys([['mod+Enter', () => !sending && send()]], [], true);

  const mergeContacts = useMemo(() => {
    const q = mergeFilter.trim().toLowerCase();
    const list = !q
      ? contacts
      : contacts.filter(
          (c) => c.email.toLowerCase().includes(q) || (c.name || '').toLowerCase().includes(q),
        );
    return list.slice(0, 200);
  }, [contacts, mergeFilter]);

  const toggleMerge = (id: number) => {
    setMergeIds((cur) => {
      if (cur.includes(id)) return cur.filter((x) => x !== id);
      if (cur.length >= MERGE_CAP) {
        notifications.show({ message: `Mail merge is limited to ${MERGE_CAP} contacts` });
        return cur;
      }
      return [...cur, id];
    });
  };

  const sendMerge = async (sure = false) => {
    if (!identity) return notifications.show({ message: 'Choose who to send from.' });
    if (identity.wildcard && !localPart.trim()) return notifications.show({ message: 'Type the address to send from.' });
    if (encrypt || sign) return notifications.show({ message: 'Turn off Encrypt/Sign before mail merge.' });
    const selected = contacts.filter((c) => mergeIds.includes(c.id));
    if (selected.length === 0) return notifications.show({ message: 'Pick at least one contact.' });
    if (!sure && forgotten()) return setForgot(() => () => void sendMerge(true));
    const base = buildBody();
    if (!base) return;
    setMergeOpen(false);
    setSending(true);
    const { setBatchSendActivity, isOfflineError, enqueueCompose } = await import('../lib/offline');
    setBatchSendActivity({ done: 0, total: selected.length, label: 'Mail merge' });
    let ok = 0;
    let failed = 0;
    try {
      for (let i = 0; i < selected.length; i++) {
        const c = selected[i]!;
        const vars = { name: c.name || c.email.split('@')[0] || '', email: c.email };
        const body: SendInput = {
          ...base,
          to: [c.name ? `${c.name} <${c.email}>` : c.email],
          cc: [],
          bcc: [],
          subject: mailMerge(base.subject, vars),
          text: mailMerge(base.text, vars),
          html: base.html ? mailMerge(base.html, vars) : undefined,
          draft_id: i === 0 ? base.draft_id : undefined,
        };
        try {
          if (!navigator.onLine) {
            await enqueueCompose('send', body);
          } else {
            await api.post('/send', body);
          }
          ok += 1;
        } catch (e) {
          if (isOfflineError(e)) {
            await enqueueCompose('send', body);
            ok += 1;
          } else {
            failed += 1;
          }
        }
        setBatchSendActivity({ done: i + 1, total: selected.length, label: 'Mail merge' });
      }
      savedVersion.current = edits;
      qc.invalidateQueries({ queryKey: ['messages'] });
      qc.invalidateQueries({ queryKey: ['outbox'] });
      notifications.show({
        message:
          failed === 0
            ? `Sent ${ok} personalized message${ok === 1 ? '' : 's'}`
            : `Sent ${ok}, failed ${failed}`,
      });
      void leave('send');
    } finally {
      setBatchSendActivity(null);
      setSending(false);
    }
  };

  const { data: me } = useMe();
  const sender = accounts.find(a => a.id === identity?.account_id && a.auth_type === 'ews' && !a.shared && a.smtp_host);
  const local = useLocalDirectory(me?.id, sender?.id);
  const recipientProps = { contacts, directory: local.data?.entries ?? [] };

  const title = { new: 'New message', forward: 'Forward', draft: 'Draft', restore: 'New message', reply: 'Reply', replyAll: 'Reply all' }[opts.mode];
  const undo = prefs?.undo_seconds ?? 10;

  const insertTemplate = (t: { subject?: string | null; body: string }) => {
    if (t.subject && !subject.trim()) setSubject(t.subject);
    editor?.chain().focus().insertContent(t.body).run();
  };
  const saveTemplate = async () => {
    const html = mailHtml(editor?.getHTML() ?? '');
    const name = subject.trim() || stripHtml(html).slice(0, 40) || 'Untitled';
    try {
      await api.post('/templates', { name, subject, body: html });
      qc.invalidateQueries({ queryKey: ['templates'] });
      notifications.show({ message: `Saved “${name}” as a template` });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };
  const startMerge = () => {
    setMergeIds([]);
    setMergeFilter('');
    setMergeOpen(true);
  };
  const [templatesOpen, setTemplatesOpen] = useState(false);

  const answered = m && (opts.mode === 'reply' || opts.mode === 'replyAll') ? (m.text ?? (m.html ? htmlToText(m.html) : '')) : undefined;
  const writeMenu = (size: number) => <WriteMenu editor={editor} subject={subject} context={answered} secret={encrypt || wasSecret || /BEGIN PGP MESSAGE/.test(answered ?? '')} size={size} />;

  /** Phone: one row above the keyboard, everything rare behind "…". */
  const phoneBar = (
    <div className="pm-compose-bar">
      <FileButton onChange={(f) => f && addFiles(f)} multiple>
        {(props) => (
          <button type="button" className="pm-compose-icon" onClick={props.onClick} aria-label="Attach files">
            <IconPaperclip size={21} stroke={1.75} />
          </button>
        )}
      </FileButton>
      <PictureButton size={21} onFiles={(f) => void addPictures(f)} />
      <RichTextEditor.Bold />
      <RichTextEditor.Italic />
      <RichTextEditor.BulletList />
      <RichTextEditor.Link />
      <FormatMenu editor={editor} size={21} />
      {writeMenu(21)}
      <Menu position="top-end" width={250}>
        <Menu.Target>
          <button type="button" className="pm-compose-icon" aria-label="More options">
            <IconDots size={22} stroke={1.9} />
          </button>
        </Menu.Target>
        <Menu.Dropdown className="pm-reader-menu">
          <Menu.Item leftSection={<IconClock size={18} />} onClick={() => setCustomOpen(true)}>
            Send later…
          </Menu.Item>
          <Menu.Item leftSection={<IconAlarm size={18} />} rightSection={remindDays ? <IconCheck size={16} /> : undefined} onClick={() => setRemindOpen(true)}>
            Remind me if nobody replies…
          </Menu.Item>
          <Menu.Item leftSection={<IconTemplate size={18} />} onClick={() => setTemplatesOpen(true)}>
            Templates…
          </Menu.Item>
          <Menu.Item leftSection={<IconUsers size={18} />} onClick={startMerge}>
            Mail merge…
          </Menu.Item>
          {canProtect && (
            <>
              <Menu.Divider />
              <Menu.Item leftSection={<IconPencil size={18} />} rightSection={sign ? <IconCheck size={16} /> : undefined} onClick={() => setSign((v) => !v)}>
                Sign ({smime ? 'S/MIME' : 'PGP'})
              </Menu.Item>
              <Menu.Item leftSection={<IconLock size={18} />} rightSection={encrypt ? <IconCheck size={16} /> : undefined} onClick={() => setEncrypt((v) => !v)}>
                Encrypt ({smime ? 'S/MIME' : 'PGP'})
              </Menu.Item>
              {both && (
                <Menu.Item leftSection={<IconRepeat size={18} />} onClick={switchMethod}>
                  Use {smime ? 'PGP' : 'S/MIME'} instead
                </Menu.Item>
              )}
            </>
          )}
          <Menu.Divider />
          <Menu.Item color="red" leftSection={<IconTrash size={18} />} onClick={discard}>
            Discard draft
          </Menu.Item>
        </Menu.Dropdown>
      </Menu>
    </div>
  );

  return (
    <Sheet opened onClose={close} title={sent || mobile ? undefined : title} size="100%" width={750} closeOnClickOutside={false} withCloseButton={!mobile} className="pm-compose-sheet">
      {sent ? (
        <Stack align="center" gap={16} py={48} className="pm-rise">
          <SuccessCheck />
          <Text fw={700} fz={24} ta="center" style={{ letterSpacing: '-0.02em' }}>
            {sent.scheduled ? 'Scheduled' : 'Sent'}
          </Text>
          <Text c="dimmed" fz={15} ta="center">
            {sent.scheduled ? whenLabel(sent.scheduled) : `from ${fromAddress}`}
          </Text>
        </Stack>
      ) : (
        <div
          className="pm-compose"
          ref={entered}
          style={keyboard ? { paddingBottom: keyboard } : undefined}
          // files dropped next to the text are attachments
          onDragOver={(e) => e.dataTransfer.types.includes('Files') && e.preventDefault()}
          onDrop={(e) => {
            if (e.defaultPrevented || !e.dataTransfer.files.length) return;
            e.preventDefault();
            void addFiles([...e.dataTransfer.files]);
          }}
        >
          {mobile && (
            <div className="pm-compose-top">
              <button type="button" className="pm-compose-icon" onClick={() => void close()} aria-label="Close">
                <IconX size={22} stroke={1.9} />
              </button>
              <div className="pm-compose-title">
                {title}
                {draftState !== 'idle' && <span>{draftState === 'saving' ? 'Saving…' : 'Draft saved'}</span>}
              </div>
              {(sign || encrypt) && <IconLock size={18} stroke={1.9} color="var(--pm-accent)" aria-label={encrypt ? 'Encrypted' : 'Signed'} />}
              <Button size="sm" leftSection={<IconArrowUp size={16} stroke={2.2} />} loading={sending} onClick={() => send()}>
                Send
              </Button>
            </div>
          )}
          <div className="pm-compose-headers">
            <div className="pm-compose-field">
              <label>From</label>
              <UnstyledButton onClick={() => setPicker(true)} className="pm-compose-from" aria-label="From">
                {identity && <IdentityMark identity={identity} address={identity.email.replaceAll('*', 'x')} size={22} />}
                <Text fz={15} truncate style={{ flex: 1 }}>
                  {identity ? (identity.name ? `${identity.name} · ${identity.email}` : identity.email) : 'Choose sender'}
                </Text>
                <IconChevronDown size={16} color="var(--pm-text-3)" />
              </UnstyledButton>
            </div>
            {identity?.wildcard && (
              <div className="pm-compose-field">
                <label>As</label>
                <TextInput
                  variant="unstyled"
                  value={localPart}
                  onChange={(e) => setLocalPart(e.currentTarget.value.replace(/[@\s]/g, ''))}
                  placeholder="billing"
                  autoCapitalize="none"
                  style={{ flex: 1 }}
                  aria-label="Send as"
                  rightSectionWidth={Math.min(220, identity.email.length * 8 + 8)}
                  rightSection={
                    <Text fz={15} c="dimmed" pr={4}>
                      @{identity.email.slice(2)}
                    </Text>
                  }
                />
              </div>
            )}
            <div className="pm-compose-field">
              <label>To</label>
              <RecipientInput value={to} onChange={(v) => setTo(cleanRecipients(v))} label="To" {...recipientProps} />
              {!showCc && (
                <UnstyledButton type="button" className="pm-compose-cc" onClick={() => setShowCc(true)}>
                  Cc/Bcc
                </UnstyledButton>
              )}
            </div>
            {showCc && (
              <>
                <div className="pm-compose-field">
                  <label>Cc</label>
                  <RecipientInput value={cc} onChange={(v) => setCc(cleanRecipients(v))} label="Cc" {...recipientProps} />
                </div>
                <div className="pm-compose-field">
                  <label>Bcc</label>
                  <RecipientInput value={bcc} onChange={(v) => setBcc(cleanRecipients(v))} label="Bcc" {...recipientProps} />
                </div>
              </>
            )}
            <div className="pm-compose-field">
              <label>Subject</label>
              <TextInput
                variant="unstyled"
                value={subject}
                onChange={(e) => setSubject(e.currentTarget.value)}
                placeholder="Subject"
                style={{ flex: 1 }}
                aria-label="Subject"
              />
            </div>
          </div>

          <RichTextEditor
            editor={editor}
            className="pm-editor pm-compose-editor"
            // the empty space below the text belongs to the text too
            onClick={(e) => e.target === e.currentTarget && editor?.commands.focus('end')}
          >
            <RichTextEditor.Content />
            {spellMenu}

            {identity && <SignatureEditor key={identity.id} identity={identity} />}

            {files.length > 0 && (
              <div className="pm-compose-files">
                {files.map((f, i) => (
                  <span key={i} className="pm-compose-file">
                    <IconPaperclip size={14} stroke={1.75} />
                    <span className="pm-compose-file-name">{f.filename}</span>
                    <span className="pm-num">{humanSize(f.size)}</span>
                    <button
                      type="button"
                      className="pm-compose-file-x"
                      onClick={() => setFiles((cur) => cur.filter((_, j) => j !== i))}
                      aria-label="Remove attachment"
                    >
                      <IconX size={14} stroke={1.75} />
                    </button>
                  </span>
                ))}
              </div>
            )}

            <TableTools editor={editor} />
            {mobile ? phoneBar : (
            <div className="pm-compose-bar">
              <RichTextEditor.Toolbar sticky={false} className="pm-compose-format">
                <RichTextEditor.ControlsGroup>
                  <RichTextEditor.Bold />
                  <RichTextEditor.Italic />
                  <RichTextEditor.BulletList />
                  <RichTextEditor.Link />
                </RichTextEditor.ControlsGroup>
              </RichTextEditor.Toolbar>

              <div className="pm-compose-tools">
                <FormatMenu editor={editor} />
                {writeMenu(18)}
                <PictureButton onFiles={(f) => void addPictures(f)} />
                <FileButton onChange={(f) => f && addFiles(f)} multiple>
                  {(props) => (
                    <button type="button" className="pm-compose-icon" onClick={props.onClick} aria-label="Attach files" title="Attach files">
                      <IconPaperclip size={18} stroke={1.75} />
                    </button>
                  )}
                </FileButton>
                <Menu position="top-start" width={260}>
                  <Menu.Target>
                    <button type="button" className="pm-compose-icon" aria-label="Templates" title="Templates">
                      <IconTemplate size={18} stroke={1.75} />
                    </button>
                  </Menu.Target>
                  <Menu.Dropdown>
                    <Menu.Label>Insert template</Menu.Label>
                    {templates.length === 0 && <Menu.Item disabled>No templates yet</Menu.Item>}
                    {templates.map((t) => (
                      <Menu.Item
                        key={t.id}
                        onClick={() => {
                          insertTemplate(t);
                        }}
                      >
                        {t.name}
                      </Menu.Item>
                    ))}
                    <Menu.Divider />
                    <Menu.Item
                      onClick={() => void saveTemplate()}
                    >
                      Save as template
                    </Menu.Item>
                    <Menu.Divider />
                    <Menu.Item
                      leftSection={<IconUsers size={16} />}
                      onClick={startMerge}
                    >
                      Mail merge…
                    </Menu.Item>
                  </Menu.Dropdown>
                </Menu>
                {canProtect && (
                  <>
                    <button
                      type="button"
                      className="pm-compose-icon"
                      aria-label={smime ? 'Sign with S/MIME' : 'Sign with OpenPGP'}
                      title={smime ? 'Sign with your S/MIME certificate' : loadLocalKey() ? 'Sign with your PGP key' : 'Sign (create a key under Encryption)'}
                      aria-pressed={sign}
                      data-active={sign || undefined}
                      onClick={() => setSign((v) => !v)}
                      style={sign ? { color: 'var(--mantine-color-teal-6)' } : undefined}
                    >
                      <IconPencilPlus size={18} stroke={1.75} />
                    </button>
                    <button
                      type="button"
                      className="pm-compose-icon"
                      aria-label={smime ? 'Encrypt with S/MIME' : 'Encrypt with OpenPGP'}
                      title={smime ? 'Encrypt with S/MIME, for all recipients' : recipientKey ? 'Encrypt for first To recipient (PGP/MIME)' : 'Encrypt (needs recipient public key)'}
                      aria-pressed={encrypt}
                      data-active={encrypt || undefined}
                      onClick={() => setEncrypt((v) => !v)}
                      style={encrypt ? { color: 'var(--mantine-color-teal-6)' } : undefined}
                    >
                      <IconLock size={18} stroke={1.75} />
                    </button>
                    {both && (sign || encrypt) && (
                      <button type="button" className="pm-compose-icon" style={{ width: 'auto', padding: '0 6px', fontSize: 12 }} onClick={switchMethod} title={`Use ${smime ? 'PGP' : 'S/MIME'} instead`}>
                        {smime ? 'S/MIME' : 'PGP'}
                      </button>
                    )}
                  </>
                )}
                <button type="button" className="pm-compose-icon" onClick={discard} aria-label="Discard draft" title="Discard draft">
                  <IconTrash size={18} stroke={1.75} />
                </button>
                {(draftState === 'saving' || draftState === 'saved') && (
                  <Text fz={12} c="dimmed" className="pm-compose-draft" visibleFrom="sm">
                    {draftState === 'saving' ? 'Saving…' : 'Draft saved'}
                  </Text>
                )}
              </div>

              <div className="pm-compose-send">
                <button
                  type="button"
                  className="pm-compose-icon"
                  style={remindDays ? { color: 'var(--pm-accent)' } : undefined}
                  aria-label="Remind me if nobody replies"
                  aria-pressed={!!remindDays}
                  title={remindDays ? `Reminder after ${daysLabel(remindDays)} without a reply` : 'Remind me if nobody replies'}
                  onClick={() => setRemindOpen(true)}
                >
                  <IconAlarm size={18} stroke={1.75} />
                </button>
                <Menu position="top-end" width={260}>
                  <Menu.Target>
                    <button type="button" className="pm-compose-icon" aria-label="Schedule send" title="Schedule send">
                      <IconClock size={18} stroke={1.75} />
                    </button>
                  </Menu.Target>
                  <Menu.Dropdown>
                    <Menu.Label>Send later</Menu.Label>
                    {schedulePresets().map((p) => (
                      <Menu.Item key={p.label} onClick={() => send(p.date)} rightSection={<Text fz={12} c="dimmed">{whenLabel(p.date)}</Text>}>
                        {p.label}
                      </Menu.Item>
                    ))}
                    <Menu.Item onClick={() => setCustomOpen(true)}>Pick date & time…</Menu.Item>
                  </Menu.Dropdown>
                </Menu>
                <Button size="md" leftSection={<IconArrowUp size={16} />} loading={sending} onClick={() => send()} title={undo ? `You can undo for ${undo}s` : undefined}>
                  Send
                </Button>
              </div>
            </div>
            )}
          </RichTextEditor>
        </div>
      )}
      <Sheet opened={customOpen} onClose={() => setCustomOpen(false)} title="Send later" size="auto" width={420}>
        <Stack>
          {mobile && (
            <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
              {schedulePresets().map((p) => (
                <ListRow
                  key={p.label}
                  title={p.label}
                  chevron={false}
                  subtitle={whenLabel(p.date)}
                  onClick={() => {
                    setCustomOpen(false);
                    void send(p.date);
                  }}
                />
              ))}
            </div>
          )}
          <TextInput type="datetime-local" label="Date and time" value={customAt} onChange={(e) => setCustomAt(e.currentTarget.value)} min={toLocalInput(new Date())} />
          <Button
            size="lg"
            fullWidth
            leftSection={<IconClock size={18} />}
            onClick={() => {
              setCustomOpen(false);
              send(new Date(customAt));
            }}
          >
            Schedule
          </Button>
        </Stack>
      </Sheet>
      <Sheet opened={!!forgot} onClose={() => setForgot(null)} title="Did you forget the attachment?" size="auto" width={420}>
        <Stack>
          <Text fz={14} c="dimmed">
            Your message mentions an attachment, but nothing is attached.
          </Text>
          <FileButton
            multiple
            onChange={(f) => {
              setForgot(null);
              if (f.length) void addFiles(f);
            }}
          >
            {(props) => (
              <Button size="lg" fullWidth leftSection={<IconPaperclip size={18} />} onClick={props.onClick}>
                Attach a file
              </Button>
            )}
          </FileButton>
          <Button
            size="lg"
            fullWidth
            variant="default"
            onClick={() => {
              setForgot(null);
              forgot?.();
            }}
          >
            Send anyway
          </Button>
        </Stack>
      </Sheet>
      <Sheet opened={remindOpen} onClose={() => setRemindOpen(false)} title="Remind me if nobody replies" size="auto" width={420}>
        <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
          {[undefined, 1, 3, 7, 14].map((d) => (
            <ListRow
              key={d ?? 0}
              title={d ? `After ${daysLabel(d)}` : 'No reminder'}
              chevron={false}
              right={remindDays === d ? <IconCheck size={18} color="var(--pm-accent)" /> : undefined}
              onClick={() => {
                setRemindDays(d);
                setRemindOpen(false);
              }}
            />
          ))}
        </div>
      </Sheet>
      <Sheet opened={templatesOpen} onClose={() => setTemplatesOpen(false)} title="Templates" size="auto" width={420}>
        <Stack>
          {templates.length === 0 ? (
            <Text fz={14} c="dimmed">
              No templates yet. Save this message as one to use it again.
            </Text>
          ) : (
            <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
              {templates.map((t) => (
                <ListRow
                  key={t.id}
                  title={t.name}
                  chevron={false}
                  onClick={() => {
                    setTemplatesOpen(false);
                    insertTemplate(t);
                  }}
                />
              ))}
            </div>
          )}
          <Button
            variant="default"
            onClick={() => {
              setTemplatesOpen(false);
              void saveTemplate();
            }}
          >
            Save this message as a template
          </Button>
        </Stack>
      </Sheet>
      <Sheet opened={mergeOpen} onClose={() => setMergeOpen(false)} title="Mail merge" size="auto" width={440}>
        <Stack>
          <Text fz={13} c="dimmed">
            Uses {'{{name}}'} and {'{{email}}'} in the subject and body. Each contact gets their own message.
          </Text>
          <TextInput
            placeholder="Filter contacts"
            value={mergeFilter}
            onChange={(e) => setMergeFilter(e.currentTarget.value)}
          />
          <Group gap="xs">
            <Button
              variant="subtle"
              size="compact-sm"
              onClick={() =>
                setMergeIds(
                  mergeContacts.slice(0, MERGE_CAP).map((c) => c.id),
                )
              }
            >
              Select visible
            </Button>
            <Button variant="subtle" size="compact-sm" onClick={() => setMergeIds([])}>
              Clear
            </Button>
            <Text fz={12} c="dimmed" ml="auto">
              {mergeIds.length} selected
            </Text>
          </Group>
          <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none', maxHeight: 320, overflow: 'auto' }}>
            {mergeContacts.length === 0 ? (
              <Text fz={14} c="dimmed" p="md">
                No contacts yet. Send mail once or add people in Contacts.
              </Text>
            ) : (
              mergeContacts.map((c: ContactInfo) => (
                <ListRow
                  key={c.id}
                  title={c.name || c.email}
                  subtitle={c.name ? c.email : undefined}
                  chevron={false}
                  onClick={() => toggleMerge(c.id)}
                  right={<Checkbox checked={mergeIds.includes(c.id)} readOnly tabIndex={-1} />}
                />
              ))
            )}
          </div>
          <Button size="lg" fullWidth leftSection={<IconUsers size={18} />} loading={sending} onClick={() => void sendMerge()} disabled={mergeIds.length === 0}>
            Send {mergeIds.length || ''} personalized
          </Button>
        </Stack>
      </Sheet>
      <Sheet opened={picker} onClose={() => setPicker(false)} title="Send from" size="auto">
        <Stack gap={20}>
          {accounts.map((a) => {
            const list = sendable.filter((i) => i.account_id === a.id);
            if (!list.length) return null;
            return (
              <div key={a.id}>
                {accounts.length > 1 && (
                  <Text className="pm-eyebrow" px={4} mb={8}>
                    {a.name}
                  </Text>
                )}
                <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
                  {list.map((i) => (
                    <ListRow
                      key={i.id}
                      icon={
                        <IdentityMark identity={i} address={i.email.replaceAll('*', 'x')} size={24} />
                      }
                      title={i.email}
                      subtitle={i.name || undefined}
                      active={String(i.id) === identityId}
                      chevron={false}
                      right={String(i.id) === identityId ? <IconCheck size={18} /> : undefined}
                      onClick={() => {
                        setIdentityId(String(i.id));
                        setLocalPart('');
                        setPicker(false);
                      }}
                    />
                  ))}
                </div>
              </div>
            );
          })}
          {sendable.length === 0 && (
            <Text fz={14} c="dimmed" px={4}>
              No sendable addresses. Turn off Receive only on an address in Settings.
            </Text>
          )}
        </Stack>
      </Sheet>
    </Sheet>
  );
}

/** Height of the on-screen keyboard where it covers the page (iOS) instead of shrinking it. */
function useKeyboardInset(enabled: boolean) {
  const [inset, setInset] = useState(0);
  useEffect(() => {
    const vv = window.visualViewport;
    if (!enabled || !vv) return;
    const update = () => {
      const covered = Math.round(window.innerHeight - vv.height - vv.offsetTop);
      // pinch zoom and collapsing browser bars are not a keyboard
      setInset(vv.scale === 1 && covered > 80 ? covered : 0);
    };
    update();
    vv.addEventListener('resize', update);
    vv.addEventListener('scroll', update);
    return () => {
      vv.removeEventListener('resize', update);
      vv.removeEventListener('scroll', update);
    };
  }, [enabled]);
  return inset;
}

/** The signature of the address you send from: shown under the message, editable in place. */
function SignatureEditor({ identity }: { identity: Identity }) {
  const qc = useQueryClient();
  const [value, setValue] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const save = async () => {
    setSaving(true);
    try {
      const { account_id, name, email, reply_to, is_default, notify, can_send } = identity;
      await api.put(`/identities/${identity.id}`, { account_id, name, email, reply_to, is_default, notify, can_send, signature: value });
      await qc.invalidateQueries({ queryKey: keys.identities });
      setValue(null);
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setSaving(false);
    }
  };
  if (value !== null) {
    return (
      <Stack gap={8} className="pm-compose-sig">
        <SignatureField label={`Signature for ${identity.email}`} description="Added to every message you send from this address" autoFocus value={value} onChange={setValue} />
        <Group gap={8}>
          <Button size="xs" loading={saving} onClick={() => void save()}>
            Save signature
          </Button>
          <Button size="xs" variant="default" onClick={() => setValue(null)}>
            Cancel
          </Button>
        </Group>
      </Stack>
    );
  }
  return (
    <div
      role="button"
      tabIndex={0}
      className="pm-compose-sig pm-sig-edit"
      title="Edit signature"
      aria-label="Edit signature"
      onClickCapture={(e) => {
        e.preventDefault(); // a link in the signature is not opened
        setValue(identity.signature ?? '');
      }}
      onKeyDown={(e) => e.key === 'Enter' && setValue(identity.signature ?? '')}
    >
      {identity.signature ? (
        <>
          --
          <SignatureView value={identity.signature} />
        </>
      ) : (
        '+ Add a signature for this address'
      )}
    </div>
  );
}
