import test from 'node:test';
import assert from 'node:assert/strict';
import { parseMailto } from './mailto.ts';

test('mailto links fill in the message', () => {
  assert.deepEqual(parseMailto('mailto:a%40b.test,c@d.test?subject=Hi%20there&cc=e@f.test&body=1%0D%0A2%20%26%203&x=y'), {
    to: ['a@b.test', 'c@d.test'], cc: ['e@f.test'], bcc: [], subject: 'Hi there', body: '1\r\n2 & 3',
  });
  assert.equal(parseMailto('mailto:?subject=100%').subject, '100%');
  assert.equal(parseMailto('MAILTO:a@b.test?subject=why?').subject, 'why?');
});
