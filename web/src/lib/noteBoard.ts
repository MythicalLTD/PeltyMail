// A board is a note with a heading for each column and a task for each card, the same way the
// Kanban plugin of Obsidian writes it. Everything here changes the text and nothing else.

import { eachLine, properties } from './noteText';

export interface Card {
  /** lines of the card: from … to - 1 */
  from: number;
  to: number;
  text: string;
  done: boolean;
}

export interface Column {
  title: string;
  line: number;
  cards: Card[];
}

export const NEW_BOARD = '---\nboard: true\n---\n\n## To do\n\n## Doing\n\n## Done\n';

export const isBoard = (body: string) => /^(kanban-plugin|board):/m.test(properties(body).text);

export function readBoard(body: string): Column[] {
  const end = properties(body).end;
  const skip = body.slice(0, end).split('\n').length - 1;
  const columns: Column[] = [];
  let card: Card | undefined;
  eachLine(body.slice(end), (line, n) => {
    const i = n + skip;
    const head = /^##\s+(.+?)\s*$/.exec(line);
    const task = /^[-*+] \[([ xX])\] ?(.*)$/.exec(line);
    const last = columns[columns.length - 1];
    if (head) columns.push({ title: head[1]!, line: i, cards: [] });
    else if (task && last) {
      card = { from: i, to: i + 1, text: task[2]!, done: task[1] !== ' ' };
      last.cards.push(card);
      return;
    } else if (card?.to === i && /^\s+\S/.test(line)) {
      card.to++;
      card.text += `\n${line.replace(/^(\t| {1,4})/, '')}`;
      return;
    }
    card = undefined;
  });
  return columns;
}

const write = (text: string, done: boolean) => {
  const [first, ...rest] = text.trim().split('\n');
  return [`- [${done ? 'x' : ' '}] ${first}`, ...rest.filter((l) => l.trim()).map((l) => `    ${l}`)];
};

function insertAt(lines: string[], column: Column, before: number): number {
  const at = column.cards[before];
  if (at) return at.from;
  const last = column.cards[column.cards.length - 1];
  if (last) return last.to;
  if (lines[column.line + 1]?.trim() === '' && lines[column.line + 2]?.trim() === '') return column.line + 2;
  return column.line + 1;
}

/** `before` is the place among the cards of the new column, as they are now. */
export function moveCard(body: string, card: Card, to: number, before: number): string {
  const lines = body.split('\n');
  const column = readBoard(body)[to];
  if (!column) return body;
  let at = insertAt(lines, column, before);
  if (at > card.from && at < card.to) return body;
  const moved = lines.splice(card.from, card.to - card.from);
  if (at > card.from) at -= moved.length;
  lines.splice(at, 0, ...moved);
  return lines.join('\n');
}

export function addCard(body: string, to: number, text: string): string {
  const column = readBoard(body)[to];
  if (!column || !text.trim()) return body;
  const lines = body.split('\n');
  lines.splice(insertAt(lines, column, column.cards.length), 0, ...write(text, false));
  return lines.join('\n');
}

/** An empty text deletes the card. */
export function setCard(body: string, card: Card, text: string, done = card.done): string {
  const lines = body.split('\n');
  lines.splice(card.from, card.to - card.from, ...(text.trim() ? write(text, done) : []));
  return lines.join('\n');
}

export function setColumn(body: string, line: number, title: string): string {
  const lines = body.split('\n');
  lines[line] = `## ${title.replace(/\s+/g, ' ').trim()}`;
  return lines.join('\n');
}

export const addColumn = (body: string, title: string) => `${body.trimEnd()}\n\n## ${title.replace(/\s+/g, ' ').trim()}\n`;
