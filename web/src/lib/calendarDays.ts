/** Which calendar days an event covers. All-day events are stored as UTC midnights with an
 *  exclusive end, so they are read in UTC: the date must not shift with the viewer's timezone. */
export interface Span {
  start_at: number;
  end_at: number;
  all_day: boolean;
}

const pad = (n: number) => String(n).padStart(2, '0');
export const localDay = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const dayOf = (ts: number, allDay: boolean) => (allDay ? new Date(ts * 1000).toISOString().slice(0, 10) : localDay(new Date(ts * 1000)));

export function daySpan(e: Span): [string, string] {
  // an event ending at midnight does not touch the next day
  return [dayOf(e.start_at, e.all_day), dayOf(Math.max(e.start_at, e.end_at - 1), e.all_day)];
}

export const covers = (e: Span, day: string) => {
  const [a, b] = daySpan(e);
  return a <= day && day <= b;
};

/** Form fields to timestamps. For all-day events `endDay` is the last day, inclusive. */
export function toSpan(startDay: string, startTime: string, endDay: string, endTime: string, allDay: boolean): Span {
  if (allDay) {
    const start = Date.parse(`${startDay}T00:00:00Z`) / 1000;
    return { start_at: start, end_at: Date.parse(`${endDay}T00:00:00Z`) / 1000 + 86400, all_day: true };
  }
  const at = (day: string, time: string) => Math.floor(new Date(`${day}T${time}`).getTime() / 1000);
  return { start_at: at(startDay, startTime), end_at: at(endDay, endTime), all_day: false };
}
