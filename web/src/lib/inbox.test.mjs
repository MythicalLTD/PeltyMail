import assert from 'node:assert/strict';
import { test } from 'node:test';
import { currentTab, inTab, sortLetters, stillSending } from './inbox.ts';

test('tabs show only in a plain inbox', () => {
  const at = (q, prefs, inbox = true) => currentTab(prefs, inbox, new URLSearchParams(q));
  assert.equal(at(''), 'people');
  assert.equal(at('tab=receipts&unread=1'), 'receipts');
  assert.equal(at('tab=nonsense'), 'people');
  assert.equal(at('tab=all'), 'all');
  for (const q of ['q=x', 'to=a@b.c', 's=1', 'flagged=1']) assert.equal(at(q), null);
  assert.equal(at('', { inbox_tabs: false }), null);
  assert.equal(at('', undefined, false), null);
});

test('newsletters', () => {
  const n = (address, count, read, recent, last, unsubscribed_at = null) => ({ address, count, read, recent, last, unsubscribed_at });
  const list = [n('a', 10, 10, 1, 5), n('b', 4, 0, 4, 1), n('c', 9, 0, 2, 9)];
  assert.equal(sortLetters(list, 'most').map((x) => x.address).join(''), 'bca');
  assert.equal(sortLetters(list, 'unread').map((x) => x.address).join(''), 'cba');
  assert.equal(sortLetters(list, 'newest').map((x) => x.address).join(''), 'cab');
  const day = 86400;
  assert.equal(stillSending(n('a', 1, 1, 1, 10 * day, 6 * day)), true);
  assert.equal(stillSending(n('a', 1, 1, 1, 8 * day, 6 * day)), false);
  assert.deepEqual(inTab([{ uid: 1 }, { uid: 2, category: 'people' }, { uid: 3, category: 'receipts' }], 'people').map((m) => m.uid), [1, 2]);
});
