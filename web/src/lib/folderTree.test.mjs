import test from 'node:test';
import assert from 'node:assert/strict';
import { folderTree } from './folderTree.ts';

const f = (path, extra = {}) => ({ path, name: path.split('/').pop(), delimiter: '/', special: null, ...extra });
const shape = (rows) => rows.map((r) => `${'  '.repeat(r.depth)}${r.folder.name}${r.hasChildren ? (r.expanded ? ' v' : ' >') : ''}`);

test('Gmail: special folders stay on top, labels nest by path', () => {
  const rows = folderTree(
    [
      f('INBOX', { name: 'INBOX', special: 'inbox' }),
      f('[Gmail]/Sent Mail', { special: 'sent' }),
      f('[Gmail]/Important'),
      f('Work'),
      f('Work/Clients'),
      f('Work/Clients/Acme'),
      f('Work/Admin'),
    ],
    new Set(),
  );
  assert.deepEqual(shape(rows), ['INBOX', 'Sent Mail', 'Important', 'Work v', '  Admin', '  Clients v', '    Acme']);
});

test('EWS: nests by parent id, including under the inbox', () => {
  const e = (path, name, parent, special = null) => ({ path, name, delimiter: null, special, parent });
  const rows = folderTree(
    [e('INBOX', 'Inbox', 'root', 'inbox'), e('A1', 'Projekte', 'INBOX'), e('A2', 'Kunden', 'A1'), e('B', 'Privat', 'root')],
    new Set(),
  );
  assert.deepEqual(shape(rows), ['Inbox v', '  Projekte v', '    Kunden', 'Privat']);
});

test('collapsed folders hide descendants unless the active folder is inside', () => {
  const list = [f('Work'), f('Work/Clients'), f('Work/Clients/Acme'), f('Home')];
  const rows = folderTree(list, new Set(['Work']));
  assert.deepEqual(shape(rows), ['Work >', 'Home']);
  assert.deepEqual(rows[0].hidden.map((x) => x.path), ['Work/Clients', 'Work/Clients/Acme']);
  assert.deepEqual(shape(folderTree(list, new Set(['Work']), undefined, 'Work/Clients/Acme')), [
    'Work v',
    '  Clients v',
    '    Acme',
    'Home',
  ]);
});

test('parent cycles neither loop nor hide folders', () => {
  const e = (path, parent) => ({ path, name: path, delimiter: null, special: null, parent });
  const rows = folderTree([e('X', 'Y'), e('Y', 'X'), e('Z', null)], new Set());
  assert.deepEqual(rows.map((r) => `${r.depth}${r.folder.path}`), ['0Z', '0X', '1Y']);
});
