import { forwardRef, useEffect, useImperativeHandle, useRef } from 'react';
import { notifications } from '@mantine/notifications';
import { autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap, type Completion, type CompletionContext } from '@codemirror/autocomplete';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { markdown, markdownKeymap, markdownLanguage } from '@codemirror/lang-markdown';
import { HighlightStyle, syntaxHighlighting, syntaxTree } from '@codemirror/language';
import { highlightSelectionMatches, search, searchKeymap } from '@codemirror/search';
import { Annotation, EditorSelection, EditorState, type Range } from '@codemirror/state';
import { Decoration, type DecorationSet, drawSelection, EditorView, keymap, placeholder, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import { tags as t } from '@lezer/highlight';
import { properties } from '../../lib/noteText';

export interface EditorHandle {
  insert: (text: string) => void;
  wrap: (before: string, after?: string) => void;
  /** Puts `mark` in front of the selected lines, or takes it away. */
  line: (mark: string) => void;
  toLine: (line: number) => void;
  files: (files: File[]) => void;
  focus: () => void;
}

interface Props {
  /** A different note starts a new history. */
  noteKey: string;
  body: string;
  /** The text as it is stored now, which may be newer than `body`. */
  current: () => string | undefined;
  onChange: (body: string) => void;
  onOpen: (target: string) => void;
  onTag: (tag: string) => void;
  complete: () => { notes: { title: string; folder: string }[]; files: string[]; tags: string[] };
  fileUrl: (name: string) => string | undefined;
  upload: (file: File) => Promise<string>;
}

const colors = HighlightStyle.define([
  { tag: t.heading1, class: 'cm-h1' },
  { tag: t.heading2, class: 'cm-h2' },
  { tag: t.heading3, class: 'cm-h3' },
  { tag: [t.heading4, t.heading5, t.heading6], class: 'cm-h4' },
  { tag: t.strong, fontWeight: '700' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: t.strikethrough, textDecoration: 'line-through' },
  { tag: t.monospace, class: 'cm-mono' },
  { tag: [t.link, t.url], class: 'cm-url' },
  { tag: t.quote, class: 'cm-quote' },
  { tag: [t.processingInstruction, t.contentSeparator, t.comment], class: 'cm-mark' },
]);

class Box extends WidgetType {
  constructor(readonly on: boolean) {
    super();
  }
  eq(o: Box) {
    return o.on === this.on;
  }
  toDOM(view: EditorView) {
    const el = document.createElement('input');
    el.type = 'checkbox';
    el.checked = this.on;
    el.className = 'cm-box';
    el.onmousedown = (e) => e.preventDefault();
    el.onclick = (e) => {
      e.preventDefault();
      const at = view.posAtDOM(el);
      view.dispatch({ changes: { from: at + 1, to: at + 2, insert: this.on ? ' ' : 'x' } });
    };
    return el;
  }
  ignoreEvent() {
    return true;
  }
}

class Picture extends WidgetType {
  constructor(readonly url: string, readonly width: string | undefined) {
    super();
  }
  eq(o: Picture) {
    return o.url === this.url && o.width === this.width;
  }
  toDOM(view: EditorView) {
    const el = document.createElement('img');
    el.src = this.url;
    el.className = 'cm-picture';
    el.referrerPolicy = 'no-referrer';
    if (this.width) el.width = Number(this.width);
    el.onload = () => view.requestMeasure();
    return el;
  }
  ignoreEvent() {
    return false;
  }
}

const hide = Decoration.replace({});
const wikiMark = Decoration.mark({ class: 'cm-wiki' });
const tagMark = Decoration.mark({ class: 'cm-tag' });
const highlight = Decoration.mark({ class: 'cm-highlight' });
const codeLine = Decoration.line({ class: 'cm-codeline' });
const propsLine = Decoration.line({ class: 'cm-props' });

/** Shows Markdown the way it reads, except in the line that is being written. */
function live(fileUrl: Props['fileUrl']) {
  const build = (view: EditorView): DecorationSet => {
    const { state } = view;
    const out: Range<Decoration>[] = [];
    const busy = new Set<number>();
    if (view.hasFocus) {
      for (const r of state.selection.ranges) {
        for (let n = state.doc.lineAt(r.from).number; n <= state.doc.lineAt(r.to).number; n++) busy.add(n);
      }
    }
    const props = properties(state.sliceDoc(0, 5000)).end;
    for (const { from, to } of view.visibleRanges) {
      const code: [number, number][] = [];
      syntaxTree(state).iterate({
        from,
        to,
        enter: (n) => {
          if (n.to <= props) return;
          if (n.name === 'FencedCode' || n.name === 'CodeBlock') {
            code.push([n.from, n.to]);
            for (let p = Math.max(n.from, from); p <= Math.min(n.to, to); ) {
              const l = state.doc.lineAt(p);
              out.push(codeLine.range(l.from));
              p = l.to + 1;
            }
            return false;
          }
          if (n.name === 'InlineCode') code.push([n.from, n.to]);
          if (busy.has(state.doc.lineAt(n.from).number)) return;
          if (n.name === 'HeaderMark' && state.sliceDoc(n.from, n.from + 1) === '#') {
            const space = state.sliceDoc(n.to, n.to + 1) === ' ' ? 1 : 0;
            out.push(hide.range(n.from, n.to + space));
          } else if (n.name === 'EmphasisMark' || n.name === 'StrikethroughMark' || (n.name === 'CodeMark' && n.node.parent?.name === 'InlineCode')) {
            out.push(hide.range(n.from, n.to));
          } else if (n.name === 'Link' && n.node.getChild('URL')) {
            const marks = n.node.getChildren('LinkMark');
            if (marks.length >= 2) out.push(hide.range(marks[0]!.from, marks[0]!.to), hide.range(marks[1]!.from, n.to));
            return false;
          }
        },
      });
      const inCode = (p: number) => code.some(([a, b]) => p >= a && p < b);
      for (let p = from; p <= to; ) {
        const line = state.doc.lineAt(p);
        p = line.to + 1;
        if (line.from < props) {
          out.push(propsLine.range(line.from));
          continue;
        }
        const active = busy.has(line.number);
        const whole = /^\s*!(?:\[\[([^[\]|#]+)(?:\|(\d+))?[^\]]*\]\]|\[[^\]]*\]\((\S+?)\))\s*$/.exec(line.text);
        if (whole && !active && !inCode(line.from)) {
          const url = whole[1] ? fileUrl(whole[1]) : /^https?:/i.test(whole[3]!) ? whole[3] : fileUrl(whole[3]!.split('/').pop()!);
          if (url) {
            out.push(Decoration.replace({ widget: new Picture(url, whole[2]) }).range(line.from, line.to));
            continue;
          }
        }
        for (const m of line.text.matchAll(/\[\[([^[\]\n]+)\]\]/g)) {
          const at = line.from + m.index;
          if (inCode(at)) continue;
          const end = at + m[0].length;
          out.push(wikiMark.range(at, end));
          if (!active) {
            const bar = m[1]!.indexOf('|');
            out.push(hide.range(at, at + 2 + (bar < 0 ? 0 : bar + 1)), hide.range(end - 2, end));
          }
        }
        for (const m of line.text.matchAll(/(^|[\s(])(#[\p{L}\p{N}_/-]*[\p{L}_][\p{L}\p{N}_/-]*)/gu)) {
          const at = line.from + m.index + m[1]!.length;
          if (!inCode(at)) out.push(tagMark.range(at, at + m[2]!.length));
        }
        for (const m of line.text.matchAll(/==(?=\S)(.*?\S)==/g)) {
          const at = line.from + m.index;
          if (inCode(at)) continue;
          out.push(highlight.range(at, at + m[0].length));
          if (!active) out.push(hide.range(at, at + 2), hide.range(at + m[0].length - 2, at + m[0].length));
        }
        const task = /^([\s>]*(?:[-*+]|\d+[.)])\s+)\[([ xX])\]\s/.exec(line.text);
        if (task && !inCode(line.from)) {
          const at = line.from + task[1]!.length;
          out.push(Decoration.replace({ widget: new Box(task[2] !== ' ') }).range(at, at + 3));
        }
      }
    }
    return Decoration.set(out, true);
  };
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = build(view);
      }
      update(u: ViewUpdate) {
        if (u.docChanged || u.selectionSet || u.viewportChanged || u.focusChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) this.decorations = build(u.view);
      }
    },
    { decorations: (v) => v.decorations },
  );
}

const BLOCKS: [string, string, string][] = [
  ['Heading', 'heading title', '## '],
  ['Task', 'task todo checkbox', '- [ ] '],
  ['List', 'list bullet', '- '],
  ['Quote', 'quote', '> '],
  ['Callout', 'callout tip warning info box', '> [!tip] Title\n> '],
  ['Table', 'table', '| Name | Value |\n| --- | --- |\n|  |  |\n'],
  ['Code', 'code', '```\n\n```\n'],
  ['Diagram', 'diagram mermaid chart flow', '```mermaid\ngraph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Go]\n  B -->|no| A\n```\n'],
  ['Formula', 'formula math latex', '$$\n\n$$\n'],
  ['Due date', 'due date task deadline', '📅 %date%'],
  ['Line', 'line divider', '---\n'],
  ['Date', 'date today', '%date%'],
  ['Time', 'time now', '%time%'],
];

const today = () => new Date().toLocaleDateString('sv');
const clock = () => new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

function completions(complete: Props['complete']) {
  return (c: CompletionContext) => {
    const link = c.matchBefore(/\[\[[^[\]|#\n]*/);
    if (link) {
      const { notes, files } = complete();
      const after = c.state.sliceDoc(c.pos, c.pos + 2) === ']]';
      const apply = (name: string) => (view: EditorView, _: Completion, from: number, to: number) => {
        view.dispatch({ changes: { from, to: after ? to + 2 : to, insert: `${name}]]` }, selection: { anchor: from + name.length + 2 } });
      };
      const seen = new Map<string, number>();
      for (const n of notes) seen.set(n.title, (seen.get(n.title) ?? 0) + 1);
      return {
        from: link.from + 2,
        options: [
          ...notes.map((n) => ({ label: n.title, detail: n.folder, apply: apply(seen.get(n.title)! > 1 && n.folder ? `${n.folder}/${n.title}` : n.title) })),
          ...files.map((f) => ({ label: f, detail: 'File', boost: -20, apply: apply(f) })),
        ],
        validFor: /^[^[\]|#\n]*$/,
      };
    }
    const tag = c.matchBefore(/(?:^|[\s(])#[\p{L}\p{N}_/-]+/u);
    if (tag) {
      const at = tag.text.indexOf('#') + 1;
      return { from: tag.from + at, options: complete().tags.map((label) => ({ label })), validFor: /^[\p{L}\p{N}_/-]*$/u };
    }
    const slash = c.matchBefore(/(?:^|\s)\/\w*$/);
    if (slash) {
      const from = slash.from + slash.text.indexOf('/');
      return {
        from,
        filter: false,
        options: BLOCKS.filter(([l, words]) => `${l} ${words}`.toLowerCase().includes(slash.text.trim().slice(1).toLowerCase())).map(([label, , text]) => ({
          label,
          apply: (view: EditorView, _: Completion, a: number, b: number) => {
            const insert = text.replace('%date%', today()).replace('%time%', clock());
            // the cursor goes between the marks
            const inside = insert.startsWith('```\n') ? 4 : insert.startsWith('$$') ? 3 : insert.length;
            view.dispatch({ changes: { from: a, to: b, insert }, selection: { anchor: a + inside } });
          },
        })),
      };
    }
    return null;
  };
}

function wrap(view: EditorView, before: string, after = before) {
  view.dispatch(
    view.state.changeByRange((r) => {
      const text = view.state.sliceDoc(r.from, r.to);
      const outer = view.state.sliceDoc(r.from - before.length, r.from) === before && view.state.sliceDoc(r.to, r.to + after.length) === after;
      if (outer) {
        return {
          changes: [{ from: r.from - before.length, to: r.from }, { from: r.to, to: r.to + after.length }],
          range: EditorSelection.range(r.from - before.length, r.to - before.length),
        };
      }
      return { changes: { from: r.from, to: r.to, insert: before + text + after }, range: EditorSelection.range(r.from + before.length, r.to + before.length) };
    }),
  );
  view.focus();
  return true;
}

function toggleLines(view: EditorView, mark: string) {
  const { state } = view;
  const { from, to } = state.selection.main;
  const lines = [];
  for (let n = state.doc.lineAt(from).number; n <= state.doc.lineAt(to).number; n++) lines.push(state.doc.line(n));
  const all = lines.every((l) => l.text.trimStart().startsWith(mark));
  const old = /^(\s*)(#{1,6} |[-*+] \[[ xX]\] |[-*+] |\d+[.)] |> )?/;
  view.dispatch({
    changes: lines.map((l) => {
      const m = old.exec(l.text)!;
      return { from: l.from + m[1]!.length, to: l.from + m[0].length, insert: all ? '' : mark };
    }),
  });
  view.focus();
}

/** Set on changes that come from outside the editor. */
const outside = Annotation.define<boolean>();

export const NoteEditor = forwardRef<EditorHandle, Props>(function NoteEditor(props, ref) {
  const el = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>(null);
  const p = useRef(props);
  p.current = props;

  const take = (files: File[]) => {
    for (const f of files) {
      void p.current
        .upload(f)
        .then((name) => {
          const v = view.current;
          if (!v) return;
          const at = v.state.selection.main;
          const text = `${/^(image|audio|video)\//.test(f.type) ? '!' : ''}[[${name}]]`;
          const line = v.state.doc.lineAt(at.from);
          const insert = line.text.trim() ? `\n${text}\n` : `${text}\n`;
          v.dispatch({ changes: { from: at.from, to: at.to, insert }, selection: { anchor: at.from + insert.length } });
        })
        .catch((e: Error) => notifications.show({ message: e.message }));
    }
  };

  useImperativeHandle(ref, () => ({
    insert: (text) => {
      const v = view.current!;
      v.dispatch(v.state.replaceSelection(text));
      v.focus();
    },
    wrap: (a, b) => void wrap(view.current!, a, b),
    line: (mark) => toggleLines(view.current!, mark),
    toLine: (n) => {
      const v = view.current!;
      const at = v.state.doc.line(Math.min(n + 1, v.state.doc.lines)).from;
      v.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: 'start', yMargin: 20 }) });
      v.focus();
    },
    files: take,
    focus: () => view.current!.focus(),
  }));

  useEffect(() => {
    const start = p.current.current() ?? p.current.body;
    const v = new EditorView({
      parent: el.current!,
      state: EditorState.create({
        doc: start,
        // behind the properties, where the text begins
        selection: { anchor: properties(start).end },
        extensions: [
          history(),
          drawSelection(),
          EditorView.lineWrapping,
          EditorState.allowMultipleSelections.of(true),
          markdown({ base: markdownLanguage }),
          syntaxHighlighting(colors),
          closeBrackets(),
          autocompletion({ override: [completions(() => p.current.complete())], icons: false }),
          search({ top: true }),
          highlightSelectionMatches(),
          placeholder('Write something. Type / for blocks, [[ to link a note, # for a tag.'),
          live((name) => p.current.fileUrl(name)),
          keymap.of([
            { key: 'Mod-b', run: (x) => wrap(x, '**') },
            { key: 'Mod-i', run: (x) => wrap(x, '*') },
            { key: 'Mod-e', run: (x) => wrap(x, '`') },
            { key: 'Mod-Shift-h', run: (x) => wrap(x, '==') },
            ...closeBracketsKeymap,
            ...completionKeymap,
            ...markdownKeymap,
            ...searchKeymap,
            ...historyKeymap,
            ...defaultKeymap,
            indentWithTab,
          ]),
          EditorView.contentAttributes.of({ spellcheck: 'true', autocapitalize: 'sentences', 'aria-label': 'Text of the note' }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged && !u.transactions.some((x) => x.annotation(outside))) p.current.onChange(u.state.doc.toString());
          }),
          EditorView.domEventHandlers({
            mousedown: (e, x) => {
              const hit = (e.target as HTMLElement).closest('.cm-wiki, .cm-tag, .cm-url');
              if (!hit || e.button !== 0) return false;
              const at = x.posAtDOM(hit);
              const line = x.state.doc.lineAt(at);
              const writing = x.hasFocus && x.state.selection.ranges.some((r) => r.to >= line.from && r.from <= line.to);
              if (writing && !(e.metaKey || e.ctrlKey)) return false;
              const around = (re: RegExp) => [...line.text.matchAll(re)].find((m) => at >= line.from + m.index && at <= line.from + m.index + m[0].length);
              if (hit.classList.contains('cm-wiki')) {
                const m = around(/\[\[([^[\]|#\n]+)[^[\]\n]*\]\]/g);
                if (m) p.current.onOpen(m[1]!.trim());
              } else if (hit.classList.contains('cm-tag')) p.current.onTag(hit.textContent!.slice(1));
              else {
                const m = around(/\[[^\]]*\]\((\S+?)\)|(https?:\/\/[^\s)>]+)/g);
                const url = m?.[1] ?? m?.[2] ?? '';
                if (/^(https?|mailto):/i.test(url)) window.open(url, '_blank', 'noopener,noreferrer');
                else if (url) p.current.onOpen(decodeURI(url));
                else return false;
              }
              e.preventDefault();
              return true;
            },
            paste: (e, x) => {
              const files = [...(e.clipboardData?.files ?? [])];
              const text = e.clipboardData?.getData('text/plain') ?? '';
              if (files.length && !text) {
                take(files);
                e.preventDefault();
                return true;
              }
              const r = x.state.selection.main;
              if (!r.empty && /^https?:\/\/\S+$/.test(text.trim())) {
                x.dispatch(x.state.replaceSelection(`[${x.state.sliceDoc(r.from, r.to)}](${text.trim()})`));
                e.preventDefault();
                return true;
              }
              return false;
            },
            drop: (e, x) => {
              const files = [...(e.dataTransfer?.files ?? [])];
              if (!files.length) return false;
              const at = x.posAtCoords({ x: e.clientX, y: e.clientY });
              if (at !== null) x.dispatch({ selection: { anchor: at } });
              take(files);
              e.preventDefault();
              return true;
            },
          }),
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
  }, [props.noteKey]);

  // changed on another device, or by renaming a linked note: keep the cursor and what is the same
  useEffect(() => {
    const v = view.current;
    const next = p.current.current();
    if (!v || next === undefined) return;
    const old = v.state.doc.toString();
    if (old === next) return;
    let a = 0;
    while (a < old.length && a < next.length && old[a] === next[a]) a++;
    let z = 0;
    while (z < old.length - a && z < next.length - a && old[old.length - 1 - z] === next[next.length - 1 - z]) z++;
    v.dispatch({ changes: { from: a, to: old.length - z, insert: next.slice(a, next.length - z) }, annotations: outside.of(true) });
  }, [props.body]);

  return <div ref={el} className="pn-editor" />;
});
