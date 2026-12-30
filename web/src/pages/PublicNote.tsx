import { useEffect, useMemo, useState } from 'react';
import { useComputedColorScheme } from '@mantine/core';
import { IconFileOff } from '@tabler/icons-react';
import { useNavigate } from 'react-router';
import { api, ApiError } from '../lib/api';
import { isDark, lookAttrs, parseLook } from '../lib/noteLook';
import type { RenderContext } from '../lib/noteRender';
import { EmptyState } from '../components/ui';
import { NoteView } from '../components/notes/NoteView';
import '../components/notes/notes.css';

interface PublicNote {
  title: string;
  body: string;
  theme: string;
  updated_at: number;
  /** title in small letters → address of a note that is public too */
  links: Record<string, string>;
  files: { key: string; name: string; mime: string }[];
}

const name = (target: string) => target.split('/').pop()!.replace(/\.md$/i, '').trim().toLowerCase();

export default function PublicNotePage({ token }: { token: string }) {
  const navigate = useNavigate();
  const scheme = useComputedColorScheme('dark');
  const [note, setNote] = useState<PublicNote | null>(null);
  const [problem, setProblem] = useState('');
  useEffect(() => {
    let gone = false;
    setNote(null);
    setProblem('');
    api.get<PublicNote>(`/public/notes/${encodeURIComponent(token)}`).then(
      (n) => {
        if (gone) return;
        setNote(n);
        document.title = n.title;
      },
      (e) => !gone && setProblem(e instanceof ApiError && e.status === 404 ? 'gone' : 'offline'),
    );
    return () => {
      gone = true;
    };
  }, [token]);
  const context = useMemo<RenderContext>(
    () => ({
      exists: (t) => !!note?.links[name(t)],
      file: (n) => {
        const f = note?.files.find((x) => x.name.toLowerCase() === n.toLowerCase());
        return f && { url: `/api/public/notes/${encodeURIComponent(token)}/files/${f.key}`, name: f.name, mime: f.mime };
      },
    }),
    [note, token],
  );
  if (problem) {
    return problem === 'gone' ? (
      <EmptyState icon={<IconFileOff size={26} stroke={1.5} />} title="This note is not public" text="The link is wrong, or its author stopped sharing the note." />
    ) : (
      <EmptyState icon={<IconFileOff size={26} stroke={1.5} />} title="The note could not be loaded" text="Check your connection and reload the page." />
    );
  }
  const look = parseLook(note?.theme);
  return (
    <div className="pn-paper pn-public" {...lookAttrs(look)}>
      {note && (
        <article>
          <h1 className="pn-title">{note.title}</h1>
          <NoteView body={note.body} context={context} dark={isDark(look, scheme)} onOpen={(t) => note.links[name(t)] && void navigate(`/p/${note.links[name(t)]}`)} />
          <footer>Last changed {new Date(note.updated_at * 1000).toLocaleDateString(undefined, { dateStyle: 'long' })}. Written with PeltyNotes.</footer>
        </article>
      )}
    </div>
  );
}
