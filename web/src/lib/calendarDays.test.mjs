import test from 'node:test';
import assert from 'node:assert/strict';
import { covers, daySpan, toSpan } from './calendarDays.ts';

for (const tz of ['Europe/Vienna', 'America/Los_Angeles', 'Pacific/Auckland']) {
  test(`days stay put in ${tz}`, () => {
    process.env.TZ = tz;
    const all = toSpan('2026-12-29', '', '2026-12-30', '', true);
    assert.equal(all.end_at - all.start_at, 2 * 86400);
    assert.deepEqual(daySpan(all), ['2026-12-29', '2026-12-30']);
    const late = toSpan('2026-12-29', '22:00', '2026-12-30', '00:00', false);
    assert.deepEqual(daySpan(late), ['2026-12-29', '2026-12-29']);
    assert.ok(!covers(late, '2026-12-30'));
    assert.ok(covers(toSpan('2026-12-28', '09:00', '2026-12-30', '10:00', false), '2026-12-29'));
  });
}
