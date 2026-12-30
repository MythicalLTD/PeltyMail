import { useId, type SyntheticEvent } from 'react';
import { Input } from '@mantine/core';

const BOXES = 6;

/** Six boxes with dots. A longer PIN is typed into an ordinary field. The lock screen (desktop/pages) looks the same. */
export function PinField({ label, description, value, onChange, autoFocus }: { label: string; description?: string; value: string; onChange: (v: string) => void; autoFocus?: boolean }) {
  const id = useId();
  const long = value.length > BOXES;
  // the caret cannot be seen in the boxes, so it stays at the end
  const toEnd = (e: SyntheticEvent<HTMLInputElement>) => {
    if (!long) e.currentTarget.setSelectionRange(BOXES, BOXES);
  };
  return (
    <Input.Wrapper id={id} label={label} description={description}>
      <div className="pm-pin" data-long={long || undefined}>
        <input id={id} type="password" autoComplete="off" value={value} onChange={(e) => onChange(e.currentTarget.value)} onFocus={toEnd} onClick={toEnd} onKeyUp={toEnd} data-autofocus={autoFocus || undefined} />
        <span aria-hidden>
          {Array.from({ length: BOXES }, (_, i) => (
            <i key={i} data-full={i < value.length || undefined} data-next={i === value.length || undefined} />
          ))}
        </span>
      </div>
    </Input.Wrapper>
  );
}
