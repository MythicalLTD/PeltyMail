import { Extension, type Editor } from '@tiptap/react';
import { Plugin, PluginKey, type EditorState } from '@tiptap/pm/state';
import { Decoration, DecorationSet, type EditorView } from '@tiptap/pm/view';
import type { Node } from '@tiptap/pm/model';
import type { Checker } from './checker';
import { wordsOf } from './words';

const key = new PluginKey<DecorationSet>('spelling');

export interface Mistake {
  word: string;
  from: number;
  to: number;
  x: number;
  y: number;
}

interface Found {
  text: string;
  from: number;
}

/** The person's own words: not quotes, code or links. */
function allWords(doc: Node): Found[] {
  const out: Found[] = [];
  let forwarded = false;
  doc.descendants((node, pos) => {
    if (forwarded || node.type.name === 'blockquote' || node.type.name === 'codeBlock') return false;
    if (!node.isTextblock) return true;
    if (node.textContent.startsWith('---------- Forwarded message')) {
      forwarded = true;
      return false;
    }
    let line = '';
    node.forEach((child) => {
      const skip = !child.isText || child.marks.some((m) => m.type.name === 'link' || m.type.name === 'code');
      line += skip ? ' '.repeat(child.nodeSize) : child.text;
    });
    for (const w of wordsOf(line)) out.push({ text: w.text, from: pos + 1 + w.from });
    return false;
  });
  return out;
}

function marks(state: EditorState, words: Found[], checker: Checker) {
  const { empty, head } = state.selection;
  return DecorationSet.create(
    state.doc,
    words
      // not while it is still being typed
      .filter((w) => checker.isWrong(w.text) && !(empty && head === w.from + w.text.length))
      .map((w) => Decoration.inline(w.from, w.from + w.text.length, { class: 'pm-misspelled' }, { word: w.text })),
  );
}

/** Underlines misspelled words. `onPick` is called when one is clicked. */
export const Spelling = Extension.create<{ checker: () => Checker | null; onPick: (m: Mistake) => void }>({
  name: 'spelling',
  addOptions: () => ({ checker: () => null, onPick: () => {} }),
  addProseMirrorPlugins() {
    const { checker, onPick } = this.options;
    const pick = (view: EditorView, event: MouseEvent) => {
      const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
      const hit = at && key.getState(view.state)?.find(at.pos, at.pos)[0];
      if (!hit || !(event.target as HTMLElement).closest('.pm-misspelled')) return false;
      event.preventDefault();
      event.stopPropagation();
      // below the word, not on top of it
      const start = view.coordsAtPos(hit.from);
      onPick({ word: (hit.spec as { word: string }).word, from: hit.from, to: hit.to, x: start.left, y: start.bottom });
      return true;
    };
    return [
      new Plugin<DecorationSet>({
        key,
        state: {
          init: () => DecorationSet.empty,
          apply: (tr, old) => (tr.getMeta(key) as DecorationSet | undefined) ?? old.map(tr.mapping, tr.doc),
        },
        props: {
          decorations: (state) => key.getState(state),
          // the browser's own underlines would come on top
          attributes: () => ({ spellcheck: checker() ? 'false' : 'true' }),
          handleClick: (view, _pos, event) => event.button === 0 && pick(view, event),
          handleDOMEvents: { contextmenu: pick },
        },
        view: (view) => {
          let timer = 0;
          let gone = false;
          const run = async () => {
            const c = checker();
            if (gone || view.composing) return;
            if (!c) {
              if (key.getState(view.state)?.find().length) view.dispatch(view.state.tr.setMeta(key, DecorationSet.empty));
              return;
            }
            const words = allWords(view.state.doc);
            const doc = view.state.doc;
            try {
              await c.look(words.map((w) => w.text));
            } catch {
              return; // no dictionary, no underlines
            }
            if (gone || c !== checker()) return;
            if (!view.state.doc.eq(doc)) return later();
            view.dispatch(view.state.tr.setMeta(key, marks(view.state, words, c)).setMeta('addToHistory', false));
          };
          const later = () => {
            window.clearTimeout(timer);
            timer = window.setTimeout(() => void run(), 350);
          };
          view.dom.addEventListener('pm-spelling', later);
          later();
          return {
            update: (v, before) => {
              if (!v.state.doc.eq(before.doc) || !v.state.selection.eq(before.selection)) later();
            },
            destroy: () => {
              gone = true;
              window.clearTimeout(timer);
              view.dom.removeEventListener('pm-spelling', later);
            },
          };
        },
      }),
    ];
  },
});

/** Other languages or a new word: look at everything again. */
export const checkAgain = (editor: Editor | null) => {
  if (editor && !editor.isDestroyed) editor.view.dom.dispatchEvent(new Event('pm-spelling'));
};
