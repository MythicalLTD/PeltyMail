import test from 'node:test';
import assert from 'node:assert/strict';
import { recipientSuggestions } from './recipientSuggestions.ts';

test('matches display name or email, preferring recent contacts and deduplicating by address', () => {
  const contacts = [{ name: 'Local Ann', email: 'Ann@example.org' }];
  const oab = [['Directory Ann', 'ann@example.org'], ['Anna', 'other@example.org']];
  assert.deepEqual(recipientSuggestions(' ANN ', contacts, oab).map(x => x.value), ['Ann@example.org', 'other@example.org']);
  assert.equal(recipientSuggestions('other@', contacts, oab)[0].label, 'Anna <other@example.org>');
  assert.equal(recipientSuggestions(' ', [], oab).length, 0);
});

test('stops scanning when the dropdown is full', () => {
  const directory = Array.from({ length: 6 }, (_, i) => ['Directory', `${i}@example.org`]);
  Object.defineProperty(directory, 6, { get() { throw new Error('read past limit'); } });
  assert.equal(recipientSuggestions('dir', [], directory).length, 6);
});
