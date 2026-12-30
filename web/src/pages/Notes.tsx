import { lazy, memo, type ReactNode, Suspense, useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';
import { ActionIcon, Button, Group, Menu, Modal, SegmentedControl, Stack, Switch, Text, TextInput, Tooltip, UnstyledButton, useComputedColorScheme } from '@mantine/core';
import { useHotkeys } from '@mantine/hooks';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import {
  IconAffiliate, IconArrowLeft, IconBold, IconCalendarEvent, IconCheckbox, IconChevronLeft, IconChevronRight, IconCode, IconLayoutKanban, IconListCheck, IconPresentation, IconCopy, IconDots, IconDownload, IconFilePlus, IconFolder, IconHeading,
  IconHistory, IconItalic, IconLayoutSidebarRight, IconLink, IconList, IconNotebook, IconPalette, IconPhoto, IconPin, IconPinFilled, IconPlus, IconPrinter, IconSearch,
  IconTemplate, IconTrash, IconUpload, IconWorld, IconX,
} from '@tabler/icons-react';
import { useNavigate, useParams, useSearchParams } from 'react-router';
import { api } from '../lib/api';
import { isLocalApp } from '../lib/desktop';
import { importNotes } from '../lib/noteImport';
import { FONTS, isDark, type Look, lookAttrs, lookText, parseLook, THEMES, WIDTHS } from '../lib/noteLook';
import {
  addFile, addNote, cleanTitle, deleteFile, fileUrl, getNotes, moveFolder, type Note, type NoteFile, type NotesState, publishNote, purgeNote, renameNote, resolver, syncNotes, updateNote, useNotes,
} from '../lib/notes';
import { DUE, eachLine, findMention, parseNote, search, type Task, toggleLine, toggleTask } from '../lib/noteText';
import { isBoard, NEW_BOARD } from '../lib/noteBoard';
import { NoteBoard } from '../components/notes/NoteBoard';
import { NoteSlides } from '../components/notes/NoteSlides';
import type { RenderContext } from '../lib/noteRender';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { Sidebar, TabBar, useIsDesktop } from '../components/Shell';
import { EmptyState, Sheet } from '../components/ui';
import { NoteView, scrollToHeading } from '../components/notes/NoteView';
import type { EditorHandle } from '../components/notes/NoteEditor';
import '../components/notes/notes.css';

const NoteEditor = lazy(() => import('../components/notes/NoteEditor').then((m) => ({ default: m.NoteEditor })));
const NoteGraph = lazy(() => import('../components/notes/NoteGraph').then((m) => ({ default: m.NoteGraph })));

type Mode = 'edit' | 'split' | 'read' | 'board';
type Tab = 'folders' | 'recent' | 'tags' | 'days';

const remembered = <T extends string>(key: string, or: T) => (localStorage.getItem(key) as T) || or;
const fail = (e: unknown) => notifications.show({ message: (e as Error).message });
const isoDay = (d = new Date()) => d.toLocaleDateString('sv');
const byTitle = (a: Note, b: Note) => a.title.localeCompare(b.title, undefined, { numeric: true, sensitivity: 'base' });
const mb = (n: number) => (n > 1024 * 1024 ? `${(n / 1024 / 1024).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

/** {{date}}, {{time}} and {{title}} in a template. */
function fill(template: string, title: string) {
  return template
    .replace(/\{\{\s*date\s*\}\}/gi, isoDay())
    .replace(/\{\{\s*time\s*\}\}/gi, new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }))
    .replace(/\{\{\s*title\s*\}\}/gi, title);
}

const isTemplate = (n: Note) => !n.trashed && /^templates?$/i.test(n.folder.split('/')[0]!);

/** The note of a day, today if none is given. */
function openDay(go: (key: string) => void, title = isoDay()) {
  const all = [...getNotes().notes.values()];
  const old = all.find((n) => !n.trashed && n.title === title);
  if (old) return go(old.key);
  const template = all.find((n) => isTemplate(n) && /^daily$/i.test(n.title));
  go(addNote({ title, folder: 'Daily', body: template ? fill(template.body, title).replaceAll(isoDay(), title) : '' }).key);
}

export default function NotesPage() {
  const desktop = useIsDesktop();
  const { key } = useParams();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const state = useNotes();
  const [q, setQ] = useState('');
  const [quick, setQuick] = useState(false);
  const go = (k: string) => void navigate(`/notes/${k}`);
  const create = (folder = '', title = 'Untitled', body = '') => {
    const n = addNote({ title, folder, body });
    void navigate(`/notes/${n.key}`, { state: { fresh: true } });
  };

  // from the command palette
  useEffect(() => {
    if (!state.ready) return;
    if (params.get('new')) {
      setParams({}, { replace: true });
      create();
    } else if (params.get('today')) {
      setParams({}, { replace: true });
      openDay(go);
    }
  }, [params, state.ready]); // eslint-disable-line react-hooks/exhaustive-deps

  useHotkeys([['mod+O', () => setQuick(true)], ['mod+alt+N', () => create()]], []);

  const note = key ? state.notes.get(key) : undefined;
  useEffect(() => {
    if (note) localStorage.setItem('pm-last-note', note.key);
  }, [note?.key]); // eslint-disable-line react-hooks/exhaustive-deps
  // a wide screen has room for the note next to the list
  useEffect(() => {
    if (!desktop || key || !state.ready || params.size) return;
    const last = state.notes.get(localStorage.getItem('pm-last-note') ?? '');
    if (last && !last.trashed) void navigate(`/notes/${last.key}`, { replace: true });
  }, [desktop, key, state.ready]); // eslint-disable-line react-hooks/exhaustive-deps

  const list = <NoteList state={state} active={key} q={q} setQ={setQ} go={go} create={create} />;
  const main = !state.ready ? null : key === 'graph' ? (
    <GraphPage state={state} go={go} back={!desktop} onTag={(t) => { setQ(`#${t}`); void navigate('/notes'); }} create={create} />
  ) : key === 'tasks' ? (
    <TasksPage state={state} go={go} back={!desktop} />
  ) : key === 'files' ? (
    <FilesPage state={state} back={!desktop} />
  ) : key === 'trash' ? (
    <TrashPage state={state} back={!desktop} go={go} />
  ) : note ? (
    <NotePane key={note.key} note={note} state={state} desktop={desktop} go={go} create={create} onTag={(t) => { setQ(`#${t}`); if (!desktop) void navigate('/notes'); }} />
  ) : (
    <EmptyState
      icon={<IconNotebook size={26} stroke={1.5} />}
      title={key ? 'This note is gone' : 'Your notes'}
      text={key ? 'It was deleted, maybe on another device.' : 'Write in Markdown, link notes with [[double brackets]] and see how they connect.'}
      action={<Button onClick={() => create()}>New note</Button>}
    />
  );
  const switcher = <QuickOpen opened={quick} onClose={() => setQuick(false)} state={state} go={go} create={create} />;
  if (desktop) {
    return (
      <div className="pm-desktop-shell">
        <Sidebar />
        <main className="pm-mail-main">
          <div className="pn-page">
            {list}
            <section className="pn-main">{main}</section>
          </div>
        </main>
        {switcher}
      </div>
    );
  }
  return (
    <>
      {key ? (
        <main className="pn-phone">{main}</main>
      ) : (
        <>
          <main className="pm-has-tabbar2" style={{ minHeight: '100dvh', paddingTop: 'var(--pm-safe-top)' }}>
            {list}
          </main>
          <TabBar />
        </>
      )}
      {switcher}
    </>
  );
}

/* ---------------------------------------------------------------- list */

interface Folder {
  name: string;
  path: string;
  folders: Folder[];
  notes: Note[];
}

function tree(notes: Note[]): Folder {
  const root: Folder = { name: '', path: '', folders: [], notes: [] };
  const at = new Map([['', root]]);
  const folder = (path: string): Folder => {
    const have = at.get(path);
    if (have) return have;
    const cut = path.lastIndexOf('/');
    const f: Folder = { name: path.slice(cut + 1), path, folders: [], notes: [] };
    at.set(path, f);
    folder(cut < 0 ? '' : path.slice(0, cut)).folders.push(f);
    return f;
  };
  for (const n of notes) folder(n.folder).notes.push(n);
  for (const f of at.values()) {
    f.folders.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }));
    f.notes.sort(byTitle);
  }
  return root;
}

const Row = memo(function Row({ note, active, depth = 0, hint, go }: { note: Note; active: boolean; depth?: number; hint?: string; go: (k: string) => void }) {
  return (
    <button
      type="button"
      className="pn-row"
      data-active={active || undefined}
      aria-current={active ? 'page' : undefined}
      style={{ paddingLeft: 12 + depth * 14 }}
      draggable
      onDragStart={(e) => e.dataTransfer.setData('text/x-note', note.key)}
      onClick={() => go(note.key)}
    >
      <span className="pn-row-title">{note.title}</span>
      {note.pinned && <IconPinFilled size={12} aria-label="Pinned" />}
      {note.public && <IconWorld size={13} stroke={1.8} aria-label="Public" />}
      {hint && <span className="pn-row-hint">{hint}</span>}
    </button>
  );
});

function NoteList({ state, active, q, setQ, go, create }: { state: NotesState; active?: string; q: string; setQ: (q: string) => void; go: (k: string) => void; create: (folder?: string, title?: string, body?: string) => void }) {
  const notes = useDeferredValue(state.notes);
  const query = useDeferredValue(q.trim());
  const [tab, setTab] = useState<Tab>(() => remembered<Tab>('pm-notes-tab', 'folders'));
  const [closed, setClosed] = useState<Set<string>>(() => new Set(remembered('pm-notes-closed', '').split('\n').filter(Boolean)));
  const [importing, setImporting] = useState(false);
  const [look, setLook] = useState(false);
  const live = useMemo(() => [...notes.values()].filter((n) => !n.trashed), [notes]);
  const root = useMemo(() => tree(live), [live]);
  const recent = useMemo(() => [...live].sort((a, b) => b.updated_at - a.updated_at).slice(0, 100), [live]);
  const tags = useMemo(() => {
    const all = new Map<string, number>();
    for (const n of live) for (const t of parseNote(n).tags) all.set(t, (all.get(t) ?? 0) + 1);
    return [...all].sort((a, b) => a[0].localeCompare(b[0]));
  }, [live]);
  const hits = useMemo(() => {
    if (!query) return null;
    const test = search(query);
    return live
      .flatMap((n) => {
        const hit = test(n);
        return hit ? [{ n, hit }] : [];
      })
      .sort((a, b) => b.hit.score - a.hit.score || b.n.updated_at - a.n.updated_at)
      .slice(0, 200);
  }, [live, query]);
  const pinned = useMemo(() => live.filter((n) => n.pinned).sort(byTitle), [live]);

  const toggle = (path: string) => {
    const next = new Set(closed);
    if (!next.delete(path)) next.add(path);
    setClosed(next);
    localStorage.setItem('pm-notes-closed', [...next].join('\n'));
  };
  const drop = (path: string) => ({
    onDragOver: (e: React.DragEvent) => {
      if (e.dataTransfer.types.includes('text/x-note')) {
        e.preventDefault();
        e.currentTarget.setAttribute('data-over', '');
      }
    },
    onDragLeave: (e: React.DragEvent) => e.currentTarget.removeAttribute('data-over'),
    onDrop: (e: React.DragEvent) => {
      e.currentTarget.removeAttribute('data-over');
      const k = e.dataTransfer.getData('text/x-note');
      if (k) updateNote(k, { folder: path });
    },
  });
  const renameFolder = (f: Folder) =>
    ask('Rename folder', f.path, 'Rename', (v) => {
      const to = v.split('/').map((s) => s.trim()).filter(Boolean).join('/');
      if (to === f.path || to.startsWith(`${f.path}/`)) return;
      moveFolder(f.path, to);
    });
  const folders = (f: Folder, depth: number): ReactNode => (
    <>
      {f.folders.map((x) => (
        <div key={x.path}>
          <div className="pn-folder" {...drop(x.path)}>
            <button type="button" style={{ paddingLeft: 8 + depth * 14 }} aria-expanded={!closed.has(x.path)} onClick={() => toggle(x.path)}>
              <IconChevronRight size={14} stroke={2} />
              <span>{x.name}</span>
            </button>
            <Menu position="bottom-end" width={190}>
              <Menu.Target>
                <ActionIcon variant="subtle" color="gray" size={26} aria-label={`Actions for ${x.name}`}><IconDots size={15} /></ActionIcon>
              </Menu.Target>
              <Menu.Dropdown>
                <Menu.Item onClick={() => create(x.path)}>New note here</Menu.Item>
                <Menu.Item onClick={() => ask('New folder', '', 'Create', (v) => create(`${x.path}/${v}`))}>New folder here</Menu.Item>
                <Menu.Item onClick={() => renameFolder(x)}>Rename or move…</Menu.Item>
              </Menu.Dropdown>
            </Menu>
          </div>
          {!closed.has(x.path) && folders(x, depth + 1)}
        </div>
      ))}
      {f.notes.map((n) => <Row key={n.key} note={n} active={n.key === active} depth={depth} go={go} />)}
    </>
  );

  return (
    <aside className="pn-list">
      <div className="pn-list-head">
        <h1>Notes</h1>
        <Menu position="bottom-end" width={210}>
          <Menu.Target>
            <ActionIcon variant="subtle" color="gray" size={34} aria-label="More"><IconDots size={19} /></ActionIcon>
          </Menu.Target>
          <Menu.Dropdown>
            <Menu.Item leftSection={<IconFolder size={16} />} onClick={() => ask('New folder', '', 'Create', (v) => create(v))}>New folder…</Menu.Item>
            <Menu.Item leftSection={<IconLayoutKanban size={16} />} onClick={() => create('', 'Board', NEW_BOARD)}>New board</Menu.Item>
            <Menu.Item leftSection={<IconTemplate size={16} />} onClick={() => create('Templates', 'Template', '# {{title}}\n\nCreated on {{date}} at {{time}}\n\n')}>New template</Menu.Item>
            <Menu.Item leftSection={<IconPalette size={16} />} onClick={() => setLook(true)}>Theme…</Menu.Item>
            <Menu.Divider />
            <Menu.Item leftSection={<IconUpload size={16} />} onClick={() => setImporting(true)}>Import…</Menu.Item>
            <Menu.Item leftSection={<IconDownload size={16} />} onClick={() => void syncNotes().then(() => download('/api/notes/export', 'PeltyNotes.zip'))}>Export all as Markdown</Menu.Item>
            <Menu.Divider />
            <Menu.Item leftSection={<IconPhoto size={16} />} onClick={() => go('files')}>Files</Menu.Item>
            <Menu.Item leftSection={<IconTrash size={16} />} onClick={() => go('trash')}>Trash</Menu.Item>
          </Menu.Dropdown>
        </Menu>
        <ActionIcon size={34} radius="xl" aria-label="New note" onClick={() => create()}><IconPlus size={19} /></ActionIcon>
      </div>
      <div className="pn-places">
        <button type="button" onClick={() => openDay(go)}><IconCalendarEvent size={16} stroke={1.7} />Today</button>
        <button type="button" data-active={active === 'tasks' || undefined} onClick={() => go('tasks')}><IconListCheck size={16} stroke={1.7} />Tasks</button>
        <button type="button" data-active={active === 'graph' || undefined} onClick={() => go('graph')}><IconAffiliate size={16} stroke={1.7} />Graph</button>
      </div>
      <TextInput
        className="pn-search"
        placeholder="Search words, “phrases” or #tags"
        aria-label="Search notes"
        value={q}
        onChange={(e) => setQ(e.currentTarget.value)}
        leftSection={<IconSearch size={16} />}
        rightSection={q ? <ActionIcon variant="subtle" color="gray" size={24} aria-label="Clear" onClick={() => setQ('')}><IconX size={14} /></ActionIcon> : null}
      />
      {hits ? (
        <div className="pn-rows">
          {hits.map(({ n, hit }) => <Row key={n.key} note={n} active={n.key === active} hint={hit.snippet || n.folder} go={go} />)}
          {!hits.length && <Text c="dimmed" fz="sm" p="md">Nothing found</Text>}
        </div>
      ) : (
        <>
          <SegmentedControl
            className="pn-tabs"
            size="xs"
            fullWidth
            value={tab}
            onChange={(v) => { setTab(v as Tab); localStorage.setItem('pm-notes-tab', v); }}
            data={[{ value: 'folders', label: 'Folders' }, { value: 'recent', label: 'Recent' }, { value: 'tags', label: 'Tags' }, { value: 'days', label: 'Days' }]}
          />
          <div className="pn-rows" {...(tab === 'folders' ? { onDragOver: (e: React.DragEvent) => { if (e.target === e.currentTarget) e.preventDefault(); }, onDrop: (e: React.DragEvent) => { const k = e.dataTransfer.getData('text/x-note'); if (k && e.target === e.currentTarget) updateNote(k, { folder: '' }); } } : {})}>
            {tab === 'folders' && (
              <>
                {pinned.length > 0 && <div className="pn-pinned">{pinned.map((n) => <Row key={n.key} note={n} active={n.key === active} go={go} />)}</div>}
                {folders(root, 0)}
              </>
            )}
            {tab === 'recent' && recent.map((n) => <Row key={n.key} note={n} active={n.key === active} hint={new Date(n.updated_at * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })} go={go} />)}
            {tab === 'days' && <Days notes={live} active={active} go={go} />}
            {tab === 'tags' && (
              <div className="pn-tags">
                {tags.map(([t, n]) => <button type="button" key={t} onClick={() => setQ(`#${t}`)}>#{t} <span>{n}</span></button>)}
                {!tags.length && <Text c="dimmed" fz="sm">Write #something in a note and it shows up here.</Text>}
              </div>
            )}
            {state.ready && !live.length && (tab === 'folders' || tab === 'recent') && <Text c="dimmed" fz="sm" p="md">No notes yet. Start one with the plus button, or import your Obsidian vault from the menu.</Text>}
          </div>
        </>
      )}
      <SaveState state={state} />
      <ImportSheet opened={importing} onClose={() => setImporting(false)} />
      <LookSheet opened={look} onClose={() => setLook(false)} />
    </aside>
  );
}

/** A month, with a dot on the days that have a note. */
function Days({ notes, active, go }: { notes: Note[]; active?: string; go: (k: string) => void }) {
  const days = useMemo(() => new Map(notes.filter((n) => /^\d{4}-\d\d-\d\d$/.test(n.title)).map((n) => [n.title, n])), [notes]);
  const [month, setMonth] = useState(() => {
    const d = new Date();
    return new Date(d.getFullYear(), d.getMonth(), 1);
  });
  const move = (by: number) => setMonth(new Date(month.getFullYear(), month.getMonth() + by, 1));
  // weeks start on Monday
  const lead = (month.getDay() + 6) % 7;
  const cells = Array.from({ length: 42 }, (_, i) => new Date(month.getFullYear(), month.getMonth(), i - lead + 1));
  const prefix = isoDay(month).slice(0, 7);
  return (
    <>
      <div className="pn-month">
        <header>
          <b>{month.toLocaleDateString(undefined, { month: 'long', year: 'numeric' })}</b>
          <ActionIcon variant="subtle" color="gray" size={28} aria-label="Previous month" onClick={() => move(-1)}><IconChevronLeft size={16} /></ActionIcon>
          <ActionIcon variant="subtle" color="gray" size={28} aria-label="Next month" onClick={() => move(1)}><IconChevronRight size={16} /></ActionIcon>
        </header>
        {cells.slice(0, 7).map((d) => <small key={d.getDay()}>{d.toLocaleDateString(undefined, { weekday: 'narrow' })}</small>)}
        {cells.map((d) => {
          const iso = isoDay(d);
          return (
            <button
              type="button"
              key={iso}
              aria-label={d.toLocaleDateString(undefined, { dateStyle: 'long' })}
              data-out={d.getMonth() !== month.getMonth() || undefined}
              data-today={iso === isoDay() || undefined}
              data-has={days.has(iso) || undefined}
              data-active={(active && days.get(iso)?.key === active) || undefined}
              onClick={() => openDay(go, iso)}
            >
              {d.getDate()}
            </button>
          );
        })}
      </div>
      {[...days.values()].filter((n) => n.title.startsWith(prefix)).sort((a, b) => b.title.localeCompare(a.title)).map((n) => <Row key={n.key} note={n} active={n.key === active} hint={n.body.replace(/[#>*_[\]`-]+/g, ' ').trim().slice(0, 60)} go={go} />)}
    </>
  );
}

function SaveState({ state }: { state: NotesState }) {
  const waiting = [...state.notes.values()].filter((n) => n.dirty).length;
  if (state.problem) return <div className="pn-state" data-bad>{state.problem}</div>;
  if (!state.offline) return null;
  return <div className="pn-state">{waiting ? `No connection. ${waiting} ${waiting === 1 ? 'change waits' : 'changes wait'} on this device.` : 'No connection. You can keep writing.'}</div>;
}

function download(href: string, name: string) {
  const a = document.createElement('a');
  a.href = href;
  a.download = name;
  a.click();
}

/** Asks for one line of text. */
function ask(title: string, value: string, confirm: string, done: (v: string) => void) {
  let v = value;
  const ok = () => {
    modals.closeAll();
    if (v.trim()) done(v.trim());
  };
  modals.open({
    title,
    children: (
      <form onSubmit={(e) => { e.preventDefault(); ok(); }}>
        <TextInput data-autofocus defaultValue={value} aria-label={title} onChange={(e) => { v = e.currentTarget.value; }} />
        <Group justify="flex-end" mt="md"><Button type="submit">{confirm}</Button></Group>
      </form>
    ),
  });
}

function QuickOpen({ opened, onClose, state, go, create }: { opened: boolean; onClose: () => void; state: NotesState; go: (k: string) => void; create: (folder?: string, title?: string) => void }) {
  const [q, setQ] = useState('');
  const [at, setAt] = useState(0);
  useEffect(() => {
    if (opened) setQ('');
    setAt(0);
  }, [opened]);
  const found = useMemo(() => {
    if (!opened) return [];
    const live = [...state.notes.values()].filter((n) => !n.trashed);
    if (!q.trim()) return live.sort((a, b) => b.updated_at - a.updated_at).slice(0, 12);
    const test = search(q);
    return live.map((n) => ({ n, s: test(n)?.score ?? 0 })).filter((x) => x.s).sort((a, b) => b.s - a.s).slice(0, 12).map((x) => x.n);
  }, [opened, q, state.notes]);
  const wanted = cleanTitle(q);
  const canCreate = !!wanted && !found.some((n) => n.title.toLowerCase() === wanted.toLowerCase());
  const total = found.length + (canCreate ? 1 : 0);
  const pick = (i: number) => {
    onClose();
    if (found[i]) go(found[i].key);
    else if (canCreate) create('', wanted);
  };
  return (
    <Modal opened={opened} onClose={onClose} withCloseButton={false} size="md" yOffset="12vh">
      <TextInput
        data-autofocus
        placeholder="Open or create a note"
        aria-label="Open or create a note"
        value={q}
        onChange={(e) => { setQ(e.currentTarget.value); setAt(0); }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') setAt((at + 1) % Math.max(1, total));
          else if (e.key === 'ArrowUp') setAt((at + total - 1) % Math.max(1, total));
          else if (e.key === 'Enter') pick(at);
          else return;
          e.preventDefault();
        }}
      />
      <div className="pn-quick">
        {found.map((n, i) => <button type="button" key={n.key} className="pn-row" data-active={i === at || undefined} onClick={() => pick(i)}><span className="pn-row-title">{n.title}</span><span className="pn-row-hint">{n.folder}</span></button>)}
        {canCreate && <button type="button" className="pn-row" data-active={at === found.length || undefined} onClick={() => pick(found.length)}><IconFilePlus size={16} /><span className="pn-row-title">Create “{wanted}”</span></button>}
      </div>
    </Modal>
  );
}

/* ---------------------------------------------------------------- note */

function useLook(): [Look, (l: Look) => void] {
  const { data } = usePrefs();
  const save = useSavePrefs();
  const look = useMemo(() => parseLook(data?.notes_look), [data?.notes_look]);
  return [look, (l) => void save({ notes_look: lookText(l) }).catch(fail)];
}

function NotePane({ note, state, desktop, go, create, onTag }: { note: Note; state: NotesState; desktop: boolean; go: (k: string) => void; create: (folder?: string, title?: string) => void; onTag: (t: string) => void }) {
  const navigate = useNavigate();
  const scheme = useComputedColorScheme('dark');
  const [look] = useLook();
  const [mode, setMode] = useState<Mode>(() => {
    if (isBoard(note.body)) return 'board';
    if (!note.body) return 'edit';
    const m = remembered<Mode>('pm-notes-mode', 'edit');
    return m === 'split' && !desktop ? 'read' : m;
  });
  const [panel, setPanel] = useState(() => desktop && remembered('pm-notes-panel', 'open') === 'open');
  const [slides, setSlides] = useState(false);
  const [sheet, setSheet] = useState<'public' | 'history' | 'move' | 'look' | null>(null);
  const [title, setTitle] = useState(note.title);
  const titleField = useRef<HTMLInputElement>(null);
  const editor = useRef<EditorHandle>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => setTitle(note.title), [note.title]);
  useEffect(() => {
    // a new note first wants a name
    if (window.history.state?.usr?.fresh) titleField.current?.select();
  }, []);

  const notes = useDeferredValue(state.notes);
  const find = useMemo(() => resolver(notes), [notes]);
  // only titles and places matter for links; text of other notes only where it is embedded
  const names = useMemo(() => [...notes.values()].map((n) => `${n.trashed}${n.folder}/${n.title}`).join('\n'), [notes]);
  const embeds = useMemo(() => parseNote(note).links.filter((l) => l.embed).map((l) => find(l.target)?.body ?? '').join('\n'), [note, find]);
  const context = useMemo<RenderContext>(() => {
    const files = new Map(state.files.map((f) => [f.name.toLowerCase(), f]));
    const lookup = resolver(getNotes().notes);
    return {
      exists: (t) => !!lookup(t),
      file: (name) => {
        const f = files.get(name.toLowerCase());
        return f && { url: fileUrl(f), name: f.name, mime: f.mime };
      },
      embed: (t) => lookup(t),
      tasks: true,
    };
  }, [names, embeds, state.files]);
  const body = useDeferredValue(note.body);
  const parts = useMemo(() => parseNote(note), [note]);

  const commitTitle = () => {
    const wanted = cleanTitle(title);
    if (!wanted || wanted === note.title) return setTitle(note.title);
    const n = renameNote(note.key, wanted);
    if (n) notifications.show({ message: `Links in ${n === 1 ? 'one note' : `${n} notes`} follow the new name` });
  };
  const open = (target: string, heading = '') => {
    const n = find(target);
    if (!n) {
      const cut = target.lastIndexOf('/');
      return create(cut < 0 ? note.folder : target.slice(0, cut), target.slice(cut + 1));
    }
    if (n.key === note.key) return heading && scroller.current ? scrollToHeading(scroller.current, heading) : undefined;
    void navigate(`/notes/${n.key}`, { state: heading ? { heading } : undefined });
  };
  useEffect(() => {
    const h = window.history.state?.usr?.heading as string | undefined;
    if (!h) return;
    const i = parts.headings.findIndex((x) => x.text.toLowerCase() === h.toLowerCase());
    if (i >= 0) setTimeout(() => jump(i), 150);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const board = isBoard(note.body);
  const shown = mode === 'board' && !board ? 'edit' : mode;
  const jump = (i: number) => {
    if (mode === 'board') return change('edit');
    if (mode !== 'read') editor.current?.toLine(parts.headings[i]!.line);
    if (mode !== 'edit' && scroller.current) scrollToHeading(scroller.current, i);
    if (!desktop) setPanel(false);
  };
  const change = (m: Mode) => {
    setMode(m);
    if (m !== 'board') localStorage.setItem('pm-notes-mode', m);
  };
  const upload = async (f: File) => {
    try {
      return await addFile(f);
    } catch (e) {
      throw e instanceof TypeError ? new Error('Files need a connection. Try again when you are online.') : e;
    }
  };
  const remove = () => {
    updateNote(note.key, { trashed: true });
    void navigate('/notes', { replace: true });
    localStorage.removeItem('pm-last-note');
    const id = `trash-${note.key}`;
    notifications.show({ id, message: `“${note.title}” is in the trash. Click to undo.`, style: { cursor: 'pointer' }, onClick: () => { notifications.hide(id); updateNote(note.key, { trashed: false }); go(note.key); } });
  };
  const print = () => {
    change('read');
    // after the reading view and its diagrams are there
    setTimeout(() => window.print(), 600);
  };
  useHotkeys([['mod+alt+E', () => change(mode === 'read' ? 'edit' : 'read')], ['mod+P', print]], []);

  const templates = [...notes.values()].filter((n) => isTemplate(n) && n.key !== note.key).sort(byTitle);
  const side = <SidePanel note={note} state={state} find={find} jump={jump} go={go} open={open} onTag={onTag} />;
  if (note.trashed) {
    return (
      <EmptyState
        icon={<IconTrash size={26} stroke={1.5} />}
        title={`“${note.title}” is in the trash`}
        action={<Button onClick={() => updateNote(note.key, { trashed: false })}>Restore</Button>}
      />
    );
  }
  return (
    <>
      <header className="pn-head">
        {!desktop && <ActionIcon variant="subtle" color="gray" size={38} aria-label="Back to all notes" onClick={() => void navigate('/notes')}><IconArrowLeft size={21} /></ActionIcon>}
        <div className="pn-head-title">
          <button type="button" className="pn-where" onClick={() => setSheet('move')}>{note.folder ? note.folder.replaceAll('/', ' / ') : 'No folder'}</button>
          <input
            ref={titleField}
            value={title}
            aria-label="Title"
            maxLength={200}
            onChange={(e) => setTitle(e.currentTarget.value)}
            onBlur={commitTitle}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                // the line break does not belong into the text
                e.preventDefault();
                e.currentTarget.blur();
                editor.current?.focus();
              } else if (e.key === 'Escape') setTitle(note.title);
            }}
          />
        </div>
        <span className="pn-saved" role="status">{note.dirty ? (state.offline ? 'On this device' : 'Saving…') : 'Saved'}</span>
        <SegmentedControl
          size="xs"
          value={shown}
          onChange={(v) => change(v as Mode)}
          data={[...(board ? [{ value: 'board', label: 'Board' }] : []), { value: 'edit', label: 'Write' }, ...(desktop ? [{ value: 'split', label: 'Both' }] : []), { value: 'read', label: 'Read' }]}
        />
        {desktop && (
          <Tooltip label={note.public ? 'This note is public' : 'Make public'}>
            <ActionIcon variant={note.public ? 'light' : 'subtle'} color={note.public ? undefined : 'gray'} size={34} aria-label="Public page" onClick={() => setSheet('public')}><IconWorld size={18} stroke={1.7} /></ActionIcon>
          </Tooltip>
        )}
        <Menu position="bottom-end" width={220}>
          <Menu.Target>
            <ActionIcon variant="subtle" color="gray" size={34} aria-label="More"><IconDots size={19} /></ActionIcon>
          </Menu.Target>
          <Menu.Dropdown>
            {!desktop && <Menu.Item leftSection={<IconWorld size={16} />} onClick={() => setSheet('public')}>{note.public ? 'Public page…' : 'Make public…'}</Menu.Item>}
            {!desktop && <Menu.Item leftSection={<IconLayoutSidebarRight size={16} />} onClick={() => setPanel(true)}>Outline and links</Menu.Item>}
            <Menu.Item leftSection={note.pinned ? <IconPinFilled size={16} /> : <IconPin size={16} />} onClick={() => updateNote(note.key, { pinned: !note.pinned })}>{note.pinned ? 'Unpin' : 'Pin'}</Menu.Item>
            <Menu.Item leftSection={<IconFolder size={16} />} onClick={() => setSheet('move')}>Move to folder…</Menu.Item>
            <Menu.Item leftSection={<IconFilePlus size={16} />} onClick={() => go(addNote({ title: note.title, folder: note.folder, body: note.body }).key)}>Duplicate</Menu.Item>
            <Menu.Item leftSection={<IconPresentation size={16} />} onClick={() => setSlides(true)}>Present</Menu.Item>
            <Menu.Item leftSection={<IconHistory size={16} />} onClick={() => setSheet('history')}>Older versions…</Menu.Item>
            <Menu.Item leftSection={<IconPalette size={16} />} onClick={() => setSheet('look')}>Theme…</Menu.Item>
            {templates.length > 0 && (
              <>
                <Menu.Divider />
                <Menu.Label>Insert a template</Menu.Label>
                {templates.slice(0, 8).map((n) => (
                  <Menu.Item
                    key={n.key}
                    leftSection={<IconTemplate size={16} />}
                    onClick={() => {
                      const text = fill(n.body, note.title);
                      if (shown === 'read' || shown === 'board') updateNote(note.key, { body: note.body ? `${note.body}\n${text}` : text });
                      else editor.current?.insert(text);
                    }}
                  >
                    {n.title}
                  </Menu.Item>
                ))}
              </>
            )}
            <Menu.Divider />
            <Menu.Item leftSection={<IconDownload size={16} />} onClick={() => {
              const url = URL.createObjectURL(new Blob([note.body], { type: 'text/markdown' }));
              download(url, `${note.title.replace(/[<>:"\\|?*]/g, '-')}.md`);
              setTimeout(() => URL.revokeObjectURL(url), 10_000);
            }}>Download as Markdown</Menu.Item>
            <Menu.Item leftSection={<IconPrinter size={16} />} onClick={print}>Print…</Menu.Item>
            <Menu.Item color="red" leftSection={<IconTrash size={16} />} onClick={remove}>Move to trash</Menu.Item>
          </Menu.Dropdown>
        </Menu>
        {desktop && (
          <ActionIcon variant="subtle" color="gray" size={34} aria-label="Outline and links" aria-pressed={panel} onClick={() => { setPanel(!panel); localStorage.setItem('pm-notes-panel', panel ? 'closed' : 'open'); }}>
            <IconLayoutSidebarRight size={19} stroke={1.7} />
          </ActionIcon>
        )}
      </header>
      {(shown === 'edit' || shown === 'split') && (
        <div className="pn-tools" role="toolbar" aria-label="Formatting">
          {([
            ['Heading', IconHeading, () => editor.current?.line('## ')],
            ['Bold', IconBold, () => editor.current?.wrap('**')],
            ['Italic', IconItalic, () => editor.current?.wrap('*')],
            ['List', IconList, () => editor.current?.line('- ')],
            ['Task', IconCheckbox, () => editor.current?.line('- [ ] ')],
            ['Link a note', IconLink, () => editor.current?.wrap('[[', ']]')],
            ['Code', IconCode, () => editor.current?.wrap('`')],
            ['Diagram', IconAffiliate, () => editor.current?.insert('\n```mermaid\ngraph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Go]\n  B -->|no| A\n```\n')],
            ['Picture or file', IconPhoto, () => picker.current?.click()],
          ] as const).map(([label, Icon, run]) => (
            <Tooltip key={label} label={label} openDelay={400}>
              {/* the keyboard of a phone stays open */}
              <ActionIcon variant="subtle" color="gray" size={34} aria-label={label} onMouseDown={(e) => e.preventDefault()} onClick={run}><Icon size={18} stroke={1.7} /></ActionIcon>
            </Tooltip>
          ))}
          <input ref={picker} type="file" multiple hidden onChange={(e) => { editor.current?.files([...(e.currentTarget.files ?? [])]); e.currentTarget.value = ''; }} />
        </div>
      )}
      <div className="pn-body">
        <div className="pn-paper" data-mode={shown} {...lookAttrs(look)}>
          {shown === 'board' && <NoteBoard body={note.body} context={context} dark={isDark(look, scheme)} onChange={(b) => updateNote(note.key, { body: b })} onOpen={open} onTag={onTag} />}
          {(shown === 'edit' || shown === 'split') && (
            <Suspense fallback={<div className="pn-editor" />}>
              <NoteEditor
                ref={editor}
                noteKey={note.key}
                body={note.body}
                current={() => getNotes().notes.get(note.key)?.body}
                onChange={(b) => updateNote(note.key, { body: b })}
                onOpen={(t) => open(t)}
                onTag={onTag}
                upload={upload}
                fileUrl={(name) => { const f = getNotes().files.find((x) => x.name.toLowerCase() === name.split('/').pop()!.trim().toLowerCase()); return f?.mime.startsWith('image/') ? fileUrl(f) : undefined; }}
                complete={() => {
                  const all = [...getNotes().notes.values()].filter((n) => !n.trashed && n.key !== note.key);
                  return { notes: all.sort((a, b) => b.updated_at - a.updated_at), files: getNotes().files.map((f) => f.name), tags: [...new Set(all.flatMap((n) => parseNote(n).tags))] };
                }}
              />
            </Suspense>
          )}
          {(shown === 'read' || shown === 'split') && (
            <div className="pn-read" ref={scroller}>
              {shown === 'read' && <h1 className="pn-title">{note.title}</h1>}
              <NoteView
                body={body}
                context={context}
                dark={isDark(look, scheme)}
                onOpen={open}
                onTag={onTag}
                onToggle={(nth, total) => {
                  let n = 0;
                  eachLine(note.body, (l) => { if (/^[\s>]*(?:[-*+]|\d+[.)])\s+\[[ xX]\]\s+\S/.test(l)) n++; });
                  // never tick a different one than the one that was clicked
                  if (n === total) updateNote(note.key, { body: toggleTask(note.body, nth) });
                  else notifications.show({ message: 'Please change this one while writing' });
                }}
              />
            </div>
          )}
        </div>
        {desktop && panel && <aside className="pn-side">{side}</aside>}
      </div>
      {!desktop && <Sheet opened={panel} onClose={() => setPanel(false)} title="Outline and links" size="75%">{panel && side}</Sheet>}
      {slides && <NoteSlides body={note.body} context={context} dark={isDark(look, scheme)} look={look} onClose={() => setSlides(false)} />}
      <PublicSheet note={note} state={state} opened={sheet === 'public'} onClose={() => setSheet(null)} look={look} />
      <HistorySheet note={note} opened={sheet === 'history'} onClose={() => setSheet(null)} />
      <MoveSheet note={note} notes={notes} opened={sheet === 'move'} onClose={() => setSheet(null)} />
      <LookSheet opened={sheet === 'look'} onClose={() => setSheet(null)} />
    </>
  );
}

const mentioned = new WeakMap<Note, { title: string; hit: ReturnType<typeof findMention> }>();
/** Looks through a note only once per title. */
function mention(n: Note, title: string) {
  let m = mentioned.get(n);
  if (m?.title !== title) mentioned.set(n, (m = { title, hit: findMention(n, title) }));
  return m!.hit;
}

function SidePanel({ note, state, find, jump, go, open, onTag }: { note: Note; state: NotesState; find: (t: string) => Note | undefined; jump: (i: number) => void; go: (k: string) => void; open: (t: string) => void; onTag: (t: string) => void }) {
  const notes = useDeferredValue(state.notes);
  const parts = useMemo(() => parseNote(note), [note]);
  const back = useMemo(() => {
    const out: { n: Note; line: string }[] = [];
    for (const n of notes.values()) {
      if (n.trashed || n.key === note.key) continue;
      const l = parseNote(n).links.find((x) => find(x.target)?.key === note.key);
      if (l) out.push({ n, line: n.body.split('\n').find((x) => x.includes(`[[${l.target}`))?.trim().slice(0, 140) ?? '' });
    }
    return out.sort((a, b) => b.n.updated_at - a.n.updated_at);
  }, [notes, find, note.key]);
  const mentions = useMemo(() => {
    const out: { n: Note; at: number; text: string }[] = [];
    for (const n of notes.values()) {
      if (n.trashed || n.key === note.key || back.some((b) => b.n.key === n.key)) continue;
      const m = mention(n, note.title);
      if (m) out.push({ n, ...m });
      if (out.length === 20) break;
    }
    return out;
  }, [notes, back, note.key, note.title]);
  const links = [...new Map(parts.links.filter((l) => !state.files.some((f) => f.name.toLowerCase() === l.target.toLowerCase())).map((l) => [l.target.toLowerCase(), l.target])).values()];
  const top = Math.min(6, ...parts.headings.map((h) => h.level));
  return (
    <>
      {(back.length > 0 || links.length > 0) && (
        <div className="pn-near">
          <Suspense fallback={null}><NoteGraph notes={notes} focus={note.key} onOpen={(id) => (id.startsWith('?') ? open(id.slice(1)) : id !== note.key && go(id))} /></Suspense>
        </div>
      )}
      {parts.headings.length > 0 && (
        <section>
          <h2>Outline</h2>
          {parts.headings.map((h, i) => <button type="button" key={`${h.line}`} style={{ paddingLeft: 8 + (h.level - top) * 12 }} onClick={() => jump(i)}>{h.text}</button>)}
        </section>
      )}
      <section>
        <h2>Linked from {back.length > 0 && <span>{back.length}</span>}</h2>
        {back.map(({ n, line }) => <button type="button" key={n.key} onClick={() => go(n.key)}>{n.title}{line && <small>{line}</small>}</button>)}
        {!back.length && <p>No other note links here yet.</p>}
      </section>
      {mentions.length > 0 && (
        <section>
          <h2>Named without a link <span>{mentions.length}</span></h2>
          {mentions.map(({ n, at, text }) => (
            <div key={n.key} className="pn-mention">
              <button type="button" onClick={() => go(n.key)}>{n.title}<small>…{n.body.slice(Math.max(0, at - 30), at + text.length + 30).replace(/\s+/g, ' ')}…</small></button>
              <Button
                size="compact-xs"
                variant="light"
                aria-label={`Link it in ${n.title}`}
                onClick={() => {
                  // it may have been changed since the list was made
                  const cur = getNotes().notes.get(n.key);
                  const m = cur && findMention(cur, note.title);
                  if (m) updateNote(n.key, { body: `${cur.body.slice(0, m.at)}[[${m.text === note.title ? m.text : `${note.title}|${m.text}`}]]${cur.body.slice(m.at + m.text.length)}` });
                }}
              >
                Link
              </Button>
            </div>
          ))}
        </section>
      )}
      {links.length > 0 && (
        <section>
          <h2>Links to <span>{links.length}</span></h2>
          {links.map((t) => <button type="button" key={t} data-missing={!find(t) || undefined} onClick={() => open(t)}>{t.split('/').pop()}{!find(t) && <small>Not written yet</small>}</button>)}
        </section>
      )}
      {parts.tags.length > 0 && (
        <section>
          <h2>Tags</h2>
          <div className="pn-tags">{parts.tags.map((t) => <button type="button" key={t} onClick={() => onTag(t)}>#{t}</button>)}</div>
        </section>
      )}
      <p className="pn-facts">
        {parts.words.toLocaleString()} words
        <br />
        Created {new Date(note.created_at * 1000).toLocaleDateString()}
        <br />
        Changed {new Date(note.updated_at * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })}
      </p>
    </>
  );
}

/* -------------------------------------------------------------- sheets */

function LookFields({ look, onChange }: { look: Look; onChange: (l: Look) => void }) {
  return (
    <Stack gap={16}>
      <div className="pn-themes" role="radiogroup" aria-label="Theme">
        {THEMES.map((t) => (
          <UnstyledButton key={t.key} role="radio" aria-checked={look.theme === t.key} onClick={() => onChange({ ...look, theme: t.key })}>
            <span className="pn-paper pn-swatch" data-theme={t.key} data-font={look.font}>Aa <i /></span>
            {t.name}
          </UnstyledButton>
        ))}
      </div>
      <SegmentedControl aria-label="Letters" fullWidth value={look.font} data={FONTS} onChange={(font) => onChange({ ...look, font })} />
      <SegmentedControl aria-label="Width" fullWidth value={look.width} data={WIDTHS} onChange={(width) => onChange({ ...look, width })} />
    </Stack>
  );
}

function LookSheet({ opened, onClose }: { opened: boolean; onClose: () => void }) {
  const [look, setLook] = useLook();
  return <Sheet opened={opened} onClose={onClose} title="Theme for notes"><LookFields look={look} onChange={setLook} /></Sheet>;
}

function PublicSheet({ note, state, opened, onClose, look }: { note: Note; state: NotesState; opened: boolean; onClose: () => void; look: Look }) {
  const [busy, setBusy] = useState(false);
  const shown = parseLook(note.public_theme || lookText(look));
  const set = async (on: boolean, l = shown) => {
    setBusy(true);
    await publishNote(note.key, on, lookText(l)).catch(fail);
    setBusy(false);
  };
  return (
    <Sheet opened={opened} onClose={onClose} title="Public page">
      {!state.canPublish ? (
        <Text c="dimmed" pb="md">
          {isLocalApp
            ? 'Notes on this computer have no address that others could open. Connect the app to your PeltyMail server, and notes there can be made public.'
            : state.offline ? 'This needs a connection to the server.' : 'The administrator turned public notes off on this server.'}
        </Text>
      ) : (
        <Stack gap={16} pb="md">
          <Switch checked={!!note.public} disabled={busy} label="Anyone with the link can read this note" onChange={(e) => void set(e.currentTarget.checked)} />
          {note.public ? (
            <>
              <Group gap={8} wrap="nowrap">
                <TextInput readOnly value={note.public} aria-label="Link" style={{ flex: 1 }} onFocus={(e) => e.currentTarget.select()} />
                <ActionIcon size={36} variant="light" aria-label="Copy link" onClick={() => void navigator.clipboard.writeText(note.public!).then(() => notifications.show({ message: 'Link copied' }), fail)}><IconCopy size={18} /></ActionIcon>
              </Group>
              <Button component="a" href={note.public} target="_blank" rel="noopener" variant="light">Open the page</Button>
              <Text fz="sm" fw={600}>Look of the page</Text>
              <LookFields look={shown} onChange={(l) => void set(true, l)} />
              <Text c="dimmed" fz="sm">Changes appear there as you write. Links work only to notes that are public too. Hidden text (%% like this %%) and the properties at the top are not sent. Turning this off ends the link for good.</Text>
            </>
          ) : (
            <Text c="dimmed" fz="sm">The page has a secret address and search engines are asked to stay away. The files shown in the note can be seen too. Your other notes stay private.</Text>
          )}
        </Stack>
      )}
    </Sheet>
  );
}

function HistorySheet({ note, opened, onClose }: { note: Note; opened: boolean; onClose: () => void }) {
  const [list, setList] = useState<{ id: number; created_at: number }[] | null>(null);
  const [shown, setShown] = useState<{ id: number; title: string; body: string } | null>(null);
  useEffect(() => {
    if (!opened) return;
    setList(null);
    setShown(null);
    api.get<{ id: number; created_at: number }[]>(`/notes/${note.key}/versions`).then(setList, (e) => {
      setList([]);
      // a note that was never sent has no versions
      if (note.rev) fail(e);
    });
  }, [opened, note.key]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <Sheet opened={opened} onClose={onClose} title="Older versions" width={720}>
      <div className="pn-history">
        <div>
          {list?.map((v) => (
            <button type="button" key={v.id} className="pn-row" data-active={shown?.id === v.id || undefined} onClick={() => void api.get<{ title: string; body: string }>(`/notes/${note.key}/versions/${v.id}`).then((r) => setShown({ id: v.id, ...r }), fail)}>
              {new Date(v.created_at * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })}
            </button>
          ))}
          {list && !list.length && <Text c="dimmed" fz="sm">None yet. While you write, a version is kept about every ten minutes.</Text>}
        </div>
        {shown && (
          <div>
            <pre>{shown.body}</pre>
            <Button onClick={() => { updateNote(note.key, { body: shown.body }); onClose(); notifications.show({ message: 'The older version is back' }); }}>Use this version</Button>
          </div>
        )}
      </div>
    </Sheet>
  );
}

function MoveSheet({ note, notes, opened, onClose }: { note: Note; notes: Map<string, Note>; opened: boolean; onClose: () => void }) {
  const [q, setQ] = useState('');
  useEffect(() => setQ(''), [opened]);
  const folders = useMemo(() => {
    const all = new Set<string>();
    for (const n of notes.values()) {
      if (n.trashed) continue;
      n.folder.split('/').forEach((_, i, p) => all.add(p.slice(0, i + 1).join('/')));
    }
    return [...all].filter(Boolean).sort((a, b) => a.localeCompare(b));
  }, [notes]);
  const move = (folder: string) => {
    updateNote(note.key, { folder });
    onClose();
  };
  const wanted = q.split('/').map((s) => s.trim()).filter(Boolean).join('/');
  return (
    <Sheet opened={opened} onClose={onClose} title="Move to folder">
      <form onSubmit={(e) => { e.preventDefault(); if (wanted) move(wanted); }}>
        <TextInput data-autofocus placeholder="Find a folder or type a new one, such as Work/Ideas" aria-label="Folder" value={q} onChange={(e) => setQ(e.currentTarget.value)} />
      </form>
      <div className="pn-quick">
        {wanted && !folders.includes(wanted) && <button type="button" className="pn-row" onClick={() => move(wanted)}><IconPlus size={16} />Create “{wanted}”</button>}
        {!wanted && <button type="button" className="pn-row" data-active={!note.folder || undefined} onClick={() => move('')}>No folder</button>}
        {folders.filter((f) => f.toLowerCase().includes(wanted.toLowerCase())).map((f) => <button type="button" key={f} className="pn-row" data-active={f === note.folder || undefined} onClick={() => move(f)}><IconFolder size={16} stroke={1.7} />{f}</button>)}
      </div>
    </Sheet>
  );
}

function ImportSheet({ opened, onClose }: { opened: boolean; onClose: () => void }) {
  const files = useRef<HTMLInputElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState('');
  const [problems, setProblems] = useState<string[]>([]);
  const run = async (list: FileList | null) => {
    if (!list?.length) return;
    setBusy('Reading');
    setProblems([]);
    try {
      const r = await importNotes([...list], setBusy);
      notifications.show({ message: `${r.notes} ${r.notes === 1 ? 'note' : 'notes'} and ${r.files} ${r.files === 1 ? 'file' : 'files'} imported` });
      setProblems(r.problems);
      if (!r.problems.length) onClose();
    } catch (e) {
      fail(e);
    }
    setBusy('');
  };
  return (
    <Sheet opened={opened} onClose={onClose} title="Import notes">
      <Stack gap={14} pb="md">
        <Text c="dimmed" fz="sm">Bring in Markdown files, a zip file, or a whole folder such as an Obsidian vault. Folders, links, tags and pictures are kept. The originals are not changed.</Text>
        <Button loading={!!busy} onClick={() => files.current?.click()}>Choose files or a zip</Button>
        <Button variant="light" disabled={!!busy} onClick={() => folder.current?.click()}>Choose a folder</Button>
        {busy && <Text fz="sm" role="status">{busy}…</Text>}
        {problems.length > 0 && <div className="pn-state" data-bad>{problems.length} could not be imported:<br />{problems.slice(0, 20).map((p) => <div key={p}>{p}</div>)}</div>}
        <input ref={files} type="file" multiple hidden onChange={(e) => { void run(e.currentTarget.files); }} />
        <input ref={folder} type="file" hidden {...{ webkitdirectory: '' }} onChange={(e) => { void run(e.currentTarget.files); }} />
      </Stack>
    </Sheet>
  );
}

/* ------------------------------------------------- graph, files, trash */

function Head({ title, back, children }: { title: string; back: boolean; children?: ReactNode }) {
  const navigate = useNavigate();
  return (
    <header className="pn-head">
      {back && <ActionIcon variant="subtle" color="gray" size={38} aria-label="Back to all notes" onClick={() => void navigate('/notes')}><IconArrowLeft size={21} /></ActionIcon>}
      <div className="pn-head-title"><h1>{title}</h1></div>
      {children}
    </header>
  );
}

function GraphPage({ state, go, back, onTag, create }: { state: NotesState; go: (k: string) => void; back: boolean; onTag: (t: string) => void; create: (folder?: string, title?: string) => void }) {
  const notes = useDeferredValue(state.notes);
  const [tags, setTags] = useState(false);
  const [q, setQ] = useState('');
  return (
    <>
      <Head title="Graph" back={back}>
        <TextInput size="xs" placeholder="Highlight" aria-label="Highlight in the graph" value={q} onChange={(e) => setQ(e.currentTarget.value)} style={{ width: 130 }} />
        <Switch size="sm" label="Tags" checked={tags} onChange={(e) => setTags(e.currentTarget.checked)} />
      </Head>
      <div className="pn-graph-page">
        <Suspense fallback={null}>
          <NoteGraph notes={notes} tags={tags} find={q} onOpen={(id) => (id.startsWith('#') ? onTag(id.slice(1)) : id.startsWith('?') ? create('', id.slice(1)) : go(id))} />
        </Suspense>
        {![...notes.values()].some((n) => !n.trashed) && <Text className="pn-graph-empty" c="dimmed">Notes and the links between them appear here.</Text>}
      </div>
    </>
  );
}

function TasksPage({ state, go, back }: { state: NotesState; go: (k: string) => void; back: boolean }) {
  const notes = useDeferredValue(state.notes);
  const [done, setDone] = useState(false);
  const [q, setQ] = useState('');
  const today = isoDay();
  const groups = useMemo(() => {
    const needle = q.trim().toLowerCase();
    const out: Record<string, { n: Note; t: Task }[]> = { Overdue: [], Today: [], Later: [], 'No date': [] };
    for (const n of [...notes.values()].sort((a, b) => b.updated_at - a.updated_at)) {
      if (n.trashed || isTemplate(n)) continue;
      for (const t of parseNote(n).tasks) {
        if (t.done !== done || (needle && !`${t.text} ${n.title}`.toLowerCase().includes(needle))) continue;
        out[!t.due ? 'No date' : t.due < today ? 'Overdue' : t.due === today ? 'Today' : 'Later']!.push({ n, t });
      }
    }
    for (const k of ['Overdue', 'Later']) out[k]!.sort((a, b) => a.t.due!.localeCompare(b.t.due!));
    return Object.entries(out).filter(([, l]) => l.length);
  }, [notes, done, q, today]);
  const plain = (s: string) => s.replace(DUE, '').replace(/!?\[\[(?:[^\]|]*\|)?([^\]]*)\]\]/g, '$1').replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/\*\*|==|~~|`/g, '').trim();
  return (
    <>
      <Head title="Tasks" back={back}>
        <TextInput size="xs" placeholder="Filter" aria-label="Filter tasks" value={q} onChange={(e) => setQ(e.currentTarget.value)} style={{ width: 130 }} />
        <Switch size="sm" label="Done" checked={done} onChange={(e) => setDone(e.currentTarget.checked)} />
      </Head>
      <div className="pn-plain">
        {groups.map(([name, list]) => (
          <section key={name} className="pn-tasks" data-late={(name === 'Overdue' && !done) || undefined}>
            <h2>{done && name === 'Overdue' ? 'Earlier' : name} <span>{list.length}</span></h2>
            {list.slice(0, 300).map(({ n, t }) => (
              <div key={`${n.key}:${t.line}`}>
                <input
                  type="checkbox"
                  aria-label={plain(t.text)}
                  checked={t.done}
                  onChange={() => {
                    const cur = getNotes().notes.get(n.key);
                    if (cur) updateNote(n.key, { body: toggleLine(cur.body, t) });
                  }}
                />
                <button type="button" onClick={() => go(n.key)}>
                  {plain(t.text)}
                  <small>{n.title}{t.due && name !== 'Today' ? `, ${new Date(`${t.due}T12:00`).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })}` : ''}</small>
                </button>
              </div>
            ))}
          </section>
        ))}
        {!groups.length && <Text c="dimmed" fz="sm">{done ? 'Nothing is ticked yet.' : 'Nothing open. Lines such as “- [ ] Call Ana 📅 2027-01-31” from all notes appear here.'}</Text>}
      </div>
    </>
  );
}

function FilesPage({ state, back }: { state: NotesState; back: boolean }) {
  const [unused, setUnused] = useState(false);
  const used = useMemo(() => {
    const names = new Set<string>();
    for (const n of state.notes.values()) {
      for (const l of parseNote(n).links) names.add(l.target.split('/').pop()!.toLowerCase());
      for (const m of n.body.matchAll(/\]\(([^)\s]+)/g)) {
        try {
          names.add(decodeURIComponent(m[1]!).split('/').pop()!.toLowerCase());
        } catch {
          names.add(m[1]!.split('/').pop()!.toLowerCase());
        }
      }
    }
    return names;
  }, [state.notes]);
  const isUsed = (f: NoteFile) => used.has(f.name.toLowerCase());
  const list = state.files.filter((f) => !unused || !isUsed(f)).sort((a, b) => b.created_at - a.created_at);
  return (
    <>
      <Head title="Files" back={back}><Switch size="sm" label="Only unused" checked={unused} onChange={(e) => setUnused(e.currentTarget.checked)} /></Head>
      <div className="pn-plain">
        <Text c="dimmed" fz="sm" mb="sm">{state.files.length} files, {mb(state.files.reduce((n, f) => n + f.size, 0))}</Text>
        <div className="pn-files">
          {list.map((f) => (
            <div key={f.key}>
              <a href={fileUrl(f)} target="_blank" rel="noopener">{f.mime.startsWith('image/') ? <img src={fileUrl(f)} alt="" loading="lazy" /> : <span>{f.name.split('.').pop()}</span>}</a>
              <Text fz="sm" truncate title={f.name}>{f.name}</Text>
              <Group justify="space-between" wrap="nowrap">
                <Text fz="xs" c="dimmed">{mb(f.size)}{isUsed(f) ? '' : ', unused'}</Text>
                <ActionIcon variant="subtle" color="gray" size={26} aria-label={`Delete ${f.name}`} onClick={() => modals.openConfirmModal({
                  title: `Delete “${f.name}”?`,
                  children: <Text size="sm">{isUsed(f) ? 'It is shown in a note. ' : ''}This cannot be undone.</Text>,
                  labels: { confirm: 'Delete', cancel: 'Cancel' },
                  confirmProps: { color: 'red' },
                  onConfirm: () => void deleteFile(f.key).catch(fail),
                })}><IconTrash size={15} /></ActionIcon>
              </Group>
            </div>
          ))}
        </div>
      </div>
    </>
  );
}

function TrashPage({ state, back, go }: { state: NotesState; back: boolean; go: (k: string) => void }) {
  const list = [...state.notes.values()].filter((n) => n.trashed).sort((a, b) => b.updated_at - a.updated_at);
  const [busy, setBusy] = useState(false);
  const purge = (which: Note[]) =>
    modals.openConfirmModal({
      title: which.length === 1 ? `Delete “${which[0]!.title}” forever?` : `Delete ${which.length} notes forever?`,
      children: <Text size="sm">Older versions are deleted too. This cannot be undone.</Text>,
      labels: { confirm: 'Delete forever', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: async () => {
        setBusy(true);
        try {
          for (const n of which) await purgeNote(n.key);
        } catch (e) {
          fail(e);
        }
        setBusy(false);
      },
    });
  return (
    <>
      <Head title="Trash" back={back}>{list.length > 0 && <Button size="xs" variant="light" color="red" loading={busy} onClick={() => purge(list)}>Empty trash</Button>}</Head>
      <div className="pn-plain">
        {list.map((n) => (
          <div key={n.key} className="pn-trash">
            <div><b>{n.title}</b><small>{n.body.slice(0, 100)}</small></div>
            <Button size="xs" variant="light" onClick={() => { updateNote(n.key, { trashed: false }); go(n.key); }}>Restore</Button>
            <ActionIcon variant="subtle" color="gray" aria-label={`Delete ${n.title} forever`} disabled={busy} onClick={() => purge([n])}><IconTrash size={16} /></ActionIcon>
          </div>
        ))}
        {!list.length && <Text c="dimmed" fz="sm">The trash is empty.</Text>}
      </div>
    </>
  );
}
