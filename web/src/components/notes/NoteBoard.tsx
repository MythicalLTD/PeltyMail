import { useMemo, useRef, useState } from 'react';
import { ActionIcon, Menu } from '@mantine/core';
import { IconDots, IconPlus } from '@tabler/icons-react';
import { addCard, addColumn, type Card, moveCard, readBoard, setCard, setColumn } from '../../lib/noteBoard';
import type { RenderContext } from '../../lib/noteRender';
import { NoteView } from './NoteView';

interface Props {
  body: string;
  context: RenderContext;
  dark: boolean;
  onChange: (body: string) => void;
  onOpen: (target: string, heading: string) => void;
  onTag: (tag: string) => void;
}

export function NoteBoard({ body, context, dark, onChange, onOpen, onTag }: Props) {
  const columns = useMemo(() => readBoard(body), [body]);
  const held = useRef<Card | null>(null);
  const [over, setOver] = useState('');
  const [editing, setEditing] = useState('');
  const drop = (column: number, before: number) => ({
    onDragOver: (e: React.DragEvent) => {
      if (!held.current) return;
      e.preventDefault();
      e.stopPropagation();
      setOver(`${column}:${before}`);
    },
    onDrop: (e: React.DragEvent) => {
      if (!held.current) return;
      e.preventDefault();
      e.stopPropagation();
      onChange(moveCard(body, held.current, column, before));
      held.current = null;
      setOver('');
    },
  });
  return (
    <div className="pn-board">
      {columns.map((c, i) => (
        <section key={`${c.line}`} aria-label={c.title} {...drop(i, c.cards.length)} data-over={over === `${i}:${c.cards.length}` || undefined}>
          <header>
            <Line value={c.title} label="Name of the column" onDone={(v) => v && onChange(setColumn(body, c.line, v))} />
            <span>{c.cards.length}</span>
          </header>
          <div className="pn-cards">
            {c.cards.map((card, n) => {
              const id = `${i}:${n}`;
              return editing === id ? (
                <Editor
                  key={id}
                  value={card.text}
                  onDone={(v) => {
                    setEditing('');
                    if (v !== null && v !== card.text) onChange(setCard(body, card, v));
                  }}
                />
              ) : (
                <article
                  key={id}
                  draggable
                  data-done={card.done || undefined}
                  data-over={over === id || undefined}
                  onDragStart={(e) => {
                    held.current = card;
                    e.dataTransfer.setData('text/plain', card.text);
                  }}
                  onDragEnd={() => {
                    held.current = null;
                    setOver('');
                  }}
                  onDoubleClick={() => setEditing(id)}
                  {...drop(i, n)}
                >
                  <input type="checkbox" aria-label="Done" checked={card.done} onChange={() => onChange(setCard(body, card, card.text, !card.done))} />
                  <NoteView body={card.text} context={context} dark={dark} onOpen={onOpen} onTag={onTag} />
                  <Menu position="bottom-end" width={200}>
                    <Menu.Target>
                      <ActionIcon variant="subtle" color="gray" size={24} aria-label="Card actions"><IconDots size={15} /></ActionIcon>
                    </Menu.Target>
                    <Menu.Dropdown>
                      <Menu.Item onClick={() => setEditing(id)}>Edit</Menu.Item>
                      {columns.length > 1 && <Menu.Label>Move to</Menu.Label>}
                      {columns.map((x, to) => to !== i && <Menu.Item key={x.line} onClick={() => onChange(moveCard(body, card, to, x.cards.length))}>{x.title}</Menu.Item>)}
                      <Menu.Divider />
                      <Menu.Item color="red" onClick={() => onChange(setCard(body, card, ''))}>Delete</Menu.Item>
                    </Menu.Dropdown>
                  </Menu>
                </article>
              );
            })}
          </div>
          {editing === `new:${i}` ? (
            <Editor
              value=""
              onDone={(v) => {
                setEditing('');
                if (v) onChange(addCard(body, i, v));
              }}
            />
          ) : (
            <button type="button" className="pn-add" onClick={() => setEditing(`new:${i}`)}><IconPlus size={15} />Add a card</button>
          )}
        </section>
      ))}
      <section className="pn-new-column">
        <Line value="" label="New column" onDone={(v) => v && onChange(addColumn(body, v))} />
      </section>
    </div>
  );
}

function Line({ value, label, onDone }: { value: string; label: string; onDone: (v: string) => void }) {
  return (
    <input
      key={value}
      defaultValue={value}
      placeholder={label}
      aria-label={label}
      onKeyDown={(e) => {
        if (e.key === 'Enter') e.currentTarget.blur();
      }}
      onBlur={(e) => {
        const v = e.currentTarget.value.trim();
        if (v !== value) onDone(v);
        e.currentTarget.value = value;
      }}
    />
  );
}

/** Enter saves, Shift+Enter starts a new line, Escape leaves it as it was (`null`). */
function Editor({ value, onDone }: { value: string; onDone: (v: string | null) => void }) {
  const over = useRef(false);
  const done = (v: string | null) => {
    if (over.current) return;
    over.current = true;
    onDone(v);
  };
  return (
    <textarea
      autoFocus
      defaultValue={value}
      aria-label="Text of the card"
      rows={Math.max(2, value.split('\n').length)}
      onBlur={(e) => done(e.currentTarget.value.trim() || null)}
      onKeyDown={(e) => {
        if (e.key === 'Escape') done(null);
        else if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
          e.preventDefault();
          done(e.currentTarget.value.trim() || null);
        }
      }}
    />
  );
}
