import { useEffect, useRef, useState } from 'react';
import { Menu } from '@mantine/core';
import type { Editor } from '@tiptap/react';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { Checker } from '../lib/spell/checker';
import { checkAgain, type Mistake } from '../lib/spell/extension';
import { chosenLanguages } from '../lib/spell/languages';
import { ContextMenu } from './ContextMenu';

/** Checks spelling on this device and shows what a word could have been. */
export function useSpelling() {
  const { data: prefs } = usePrefs();
  const save = useSavePrefs();
  const checker = useRef<Checker | null>(null);
  const editor = useRef<Editor | null>(null);
  const [mistake, setMistake] = useState<Mistake | null>(null);
  const [open, setOpen] = useState(false);
  const [ideas, setIdeas] = useState<string[] | null>(null);
  const langs = prefs ? chosenLanguages(prefs.spell_langs).join(',') : '';
  const words = (prefs?.spell_words ?? []).join(',');

  useEffect(() => {
    checker.current = langs ? new Checker(langs.split(','), words ? words.split(',') : []) : null;
    checkAgain(editor.current);
  }, [langs, words]);

  // the editor keeps the first function it gets
  const pick = useRef<(m: Mistake) => void>(() => {});
  pick.current = (m) => {
    setMistake(m);
    setIdeas(null);
    setOpen(true);
    checker.current?.suggest(m.word).then(setIdeas, () => setIdeas([]));
  };

  const replace = (word: string) => {
    const e = editor.current;
    if (!e || !mistake || e.state.doc.textBetween(mistake.from, mistake.to) !== mistake.word) return;
    // keeps bold and the like
    e.chain().focus().command(({ tr }) => !!tr.insertText(word, mistake.from, mistake.to)).run();
  };
  const accept = (keep: boolean) => {
    if (!mistake) return;
    checker.current?.accept(mistake.word);
    checkAgain(editor.current);
    if (keep) void save({ spell_words: [...(prefs?.spell_words ?? []), mistake.word] }).catch(() => {});
  };

  const menu = (
    <ContextMenu opened={open} onChange={setOpen} pos={{ x: mistake?.x ?? 0, y: mistake?.y ?? 0 }}>
      {ideas === null ? <Menu.Label>Looking…</Menu.Label> : ideas.length ? ideas.map((w) => <Menu.Item key={w} fw={600} onClick={() => replace(w)}>{w}</Menu.Item>) : <Menu.Label>No suggestions</Menu.Label>}
      <Menu.Divider />
      <Menu.Item onClick={() => accept(false)}>Ignore</Menu.Item>
      <Menu.Item onClick={() => accept(true)}>Add to dictionary</Menu.Item>
    </ContextMenu>
  );
  return { checker, pick, menu, again: (e: Editor | null) => void (editor.current = e) };
}
