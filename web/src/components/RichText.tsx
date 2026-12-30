import { useRef } from 'react';
import { FileButton, Popover } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { RichTextEditor } from '@mantine/tiptap';
import { EditorContent, useEditor, type Editor } from '@tiptap/react';
import {
  IconAlignCenter, IconAlignLeft, IconAlignRight, IconBlockquote, IconClearFormatting, IconColumnInsertRight, IconColumnRemove,
  IconListNumbers, IconPhoto, IconRowInsertBottom, IconRowRemove, IconSeparator, IconStrikethrough, IconTable, IconTableOff, IconTypography, IconUnderline, IconBorderAll,
} from '@tabler/icons-react';
import { cleanPaste, insertPictures, mailExtensions, mailHtml, pastedFiles, signatureAsHtml } from '../lib/richText';

const FONTS: [string, string | null][] = [
  ['Default', null],
  ['Arial', 'Arial, Helvetica, sans-serif'],
  ['Georgia', 'Georgia, serif'],
  ['Times', '"Times New Roman", Times, serif'],
  ['Verdana', 'Verdana, Geneva, sans-serif'],
  ['Courier', '"Courier New", Courier, monospace'],
];
const SIZES: [string, string | null][] = [['Small', '13px'], ['Normal', null], ['Large', '20px'], ['Huge', '28px']];
// readable on white paper and on a dark screen
const COLOURS: [string, string][] = [['Red', '#e03131'], ['Orange', '#e8590c'], ['Yellow', '#b88a00'], ['Green', '#2f9e44'], ['Teal', '#0c8599'], ['Blue', '#1c7ed6'], ['Violet', '#7950f2'], ['Pink', '#d6336c'], ['Grey', '#868e96']];
const MARKERS: [string, string][] = [['Yellow', '#ffec99'], ['Green', '#b2f2bb'], ['Blue', '#a5d8ff'], ['Pink', '#fcc2d7']];

const hold = (e: React.MouseEvent) => e.preventDefault(); // the text stays selected

export function PictureButton({ onFiles, size = 18 }: { onFiles: (f: File[]) => void; size?: number }) {
  const reset = useRef<() => void>(null);
  return (
    <FileButton
      accept="image/*"
      multiple
      resetRef={reset}
      onChange={(f) => {
        if (f.length) onFiles(f);
        reset.current?.(); // the same picture can be picked again
      }}
    >
      {(props) => (
        <button type="button" className="pm-compose-icon" onClick={props.onClick} aria-label="Insert picture" title="Insert picture">
          <IconPhoto size={size} stroke={1.75} />
        </button>
      )}
    </FileButton>
  );
}

/** Everything about how text looks, behind one button. */
export function FormatMenu({ editor, size = 18 }: { editor: Editor | null; size?: number }) {
  if (!editor) return null;
  const run = () => editor.chain().focus();
  const now = editor.getAttributes('textStyle');
  const icon = (label: string, Icon: typeof IconTable, act: () => void, active = false) => (
    <button type="button" className="pm-compose-icon" aria-label={label} title={label} aria-pressed={active} data-active={active || undefined} onMouseDown={hold} onClick={act}>
      <Icon size={18} stroke={1.75} />
    </button>
  );
  const chip = (label: string, value: string | null, current: unknown, act: () => void, style?: React.CSSProperties) => (
    <button key={label} type="button" className="pm-format-chip" data-active={(current ?? null) === value || undefined} aria-pressed={(current ?? null) === value} style={style} onMouseDown={hold} onClick={act}>
      {label}
    </button>
  );
  return (
    <Popover position="top" width={330} withinPortal trapFocus={false} shadow="md">
      <Popover.Target>
        <button type="button" className="pm-compose-icon" aria-label="Format text" title="Format text" onMouseDown={hold}>
          <IconTypography size={size} stroke={1.75} />
        </button>
      </Popover.Target>
      <Popover.Dropdown>
        <div className="pm-format">
          <div className="pm-format-row">
            {FONTS.map(([l, v]) => chip(l, v, now.fontFamily, () => (v ? run().setFontFamily(v) : run().unsetFontFamily()).run(), { fontFamily: v ?? undefined }))}
          </div>
          <div className="pm-format-row">
            {SIZES.map(([l, v]) => chip(l, v, now.fontSize, () => (v ? run().setFontSize(v) : run().unsetFontSize()).run()))}
          </div>
          <div className="pm-format-row" role="group" aria-label="Text colour">
            <span className="pm-format-label">Text</span>
            <button type="button" className="pm-swatch pm-swatch-none" aria-label="Default colour" title="Default colour" onMouseDown={hold} onClick={() => run().unsetColor().run()} />
            {COLOURS.map(([l, v]) => (
              <button key={v} type="button" className="pm-swatch" style={{ background: v }} aria-label={l} title={l} data-active={now.color === v || undefined} onMouseDown={hold} onClick={() => run().setColor(v).run()} />
            ))}
          </div>
          <div className="pm-format-row" role="group" aria-label="Highlight">
            <span className="pm-format-label">Marker</span>
            <button type="button" className="pm-swatch pm-swatch-none" aria-label="No highlight" title="No highlight" onMouseDown={hold} onClick={() => run().setMark('textStyle', { backgroundColor: null, color: now.color === '#1a1a1a' ? null : now.color }).removeEmptyTextStyle().run()} />
            {MARKERS.map(([l, v]) => (
              // dark letters, or white text on yellow could not be read in dark mode
              <button key={v} type="button" className="pm-swatch" style={{ background: v }} aria-label={`${l} highlight`} title={l} data-active={now.backgroundColor === v || undefined} onMouseDown={hold} onClick={() => run().setMark('textStyle', { backgroundColor: v, color: now.color ?? '#1a1a1a' }).run()} />
            ))}
          </div>
          <div className="pm-format-row pm-format-icons">
            {icon('Underline', IconUnderline, () => run().toggleUnderline().run(), editor.isActive('underline'))}
            {icon('Strikethrough', IconStrikethrough, () => run().toggleStrike().run(), editor.isActive('strike'))}
            {icon('Numbered list', IconListNumbers, () => run().toggleOrderedList().run(), editor.isActive('orderedList'))}
            {icon('Quote', IconBlockquote, () => run().toggleBlockquote().run(), editor.isActive('blockquote'))}
            {icon('Line', IconSeparator, () => run().setHorizontalRule().run())}
            {icon('Table', IconTable, () => (editor.isActive('image') ? run().createParagraphNear() : run()).insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run())}
          </div>
          <div className="pm-format-row pm-format-icons">
            {icon('Align left', IconAlignLeft, () => run().unsetTextAlign().run())}
            {icon('Centre', IconAlignCenter, () => run().setTextAlign('center').run(), editor.isActive({ textAlign: 'center' }))}
            {icon('Align right', IconAlignRight, () => run().setTextAlign('right').run(), editor.isActive({ textAlign: 'right' }))}
            {icon('Clear formatting', IconClearFormatting, () => run().unsetAllMarks().clearNodes().run())}
          </div>
        </div>
      </Popover.Dropdown>
    </Popover>
  );
}

/** Shown while the cursor is in a table. */
export function TableTools({ editor }: { editor: Editor | null }) {
  if (!editor?.isActive('table')) return null;
  const run = () => editor.chain().focus();
  const plain = !!editor.getAttributes('table').plain;
  const tool = (label: string, Icon: typeof IconTable, act: () => void, active = false) => (
    <button type="button" className="pm-compose-icon" aria-label={label} title={label} data-active={active || undefined} onMouseDown={hold} onClick={act}>
      <Icon size={18} stroke={1.75} />
    </button>
  );
  return (
    <div className="pm-table-tools" role="toolbar" aria-label="Table">
      {tool('Add row', IconRowInsertBottom, () => run().addRowAfter().run())}
      {tool('Add column', IconColumnInsertRight, () => run().addColumnAfter().run())}
      {tool('Remove row', IconRowRemove, () => run().deleteRow().run())}
      {tool('Remove column', IconColumnRemove, () => run().deleteColumn().run())}
      {tool(plain ? 'Show lines' : 'Hide lines', IconBorderAll, () => run().updateAttributes('table', { plain: !plain }).run(), !plain)}
      {tool('Delete table', IconTableOff, () => run().deleteTable().run())}
    </div>
  );
}

/** A signature with formatting and a logo. */
export function SignatureField({ value, onChange, label, description, autoFocus }: { value: string; onChange: (v: string) => void; label: string; description?: string; autoFocus?: boolean }) {
  const self = useRef<Editor | null>(null);
  const add = async (files: File[], pos?: number) => {
    if (!self.current) return;
    const { failed } = await insertPictures(self.current, files, { pos, small: true });
    if (failed.length) notifications.show({ message: 'This file is not a picture that can be shown here.' });
  };
  const editor = useEditor({
    extensions: mailExtensions('Best regards, …'),
    content: signatureAsHtml(value),
    autofocus: autoFocus ? 'end' : false,
    shouldRerenderOnTransaction: true,
    editorProps: {
      attributes: { 'aria-label': label },
      transformPastedHTML: (h) => cleanPaste(h, true),
      handlePaste: (_, e) => {
        const files = pastedFiles(e.clipboardData);
        if (files.length) void add(files);
        return files.length > 0;
      },
      handleDrop: (view, e, _slice, moved) => {
        const files = moved ? [] : [...(e.dataTransfer?.files ?? [])];
        if (!files.length) return false;
        e.preventDefault();
        void add(files, view.posAtCoords({ left: e.clientX, top: e.clientY })?.pos);
        return true;
      },
    },
    onUpdate: ({ editor: ed }) => {
      const html = ed.getHTML().replace(/(<p>\s*<\/p>)+$/, '');
      onChange(html ? mailHtml(html) : '');
    },
  });
  self.current = editor;
  return (
    <div className="pm-sig-field">
      <div className="pm-sig-label">{label}</div>
      {description && <div className="pm-sig-desc">{description}</div>}
      <RichTextEditor editor={editor} className="pm-editor pm-compose-editor pm-sig-editor">
        <RichTextEditor.Content />
        <TableTools editor={editor} />
        <div className="pm-sig-bar">
          <RichTextEditor.Bold />
          <RichTextEditor.Italic />
          <RichTextEditor.Link />
          <PictureButton onFiles={(f) => void add(f)} />
          <FormatMenu editor={editor} />
        </div>
      </RichTextEditor>
    </div>
  );
}

/** Shows a signature. Goes through the editor too, so nothing in it can run. */
export function SignatureView({ value }: { value: string }) {
  const editor = useEditor({ extensions: mailExtensions(''), content: signatureAsHtml(value), editable: false }, [value]);
  return <EditorContent editor={editor} className="pm-sig-view" />;
}
