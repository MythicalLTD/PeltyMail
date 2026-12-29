import { calm } from '../components/ListMotion';

/** Where the last press was, so the compose window can grow out of the button you clicked. */
let pressed: { el: Element; rect: DOMRect; at: number } | null = null;
if (typeof window !== 'undefined')
  window.addEventListener(
    'pointerdown',
    (e) => {
      const el = e.target instanceof Element ? e.target.closest('button, a, [role="button"], [role="menuitem"]') : null;
      pressed = el ? { el, rect: el.getBoundingClientRect(), at: performance.now() } : null;
    },
    true,
  );

/** The button behind a compose that opens right now; none when it came from the keyboard. */
export const composeOrigin = () => (pressed && performance.now() - pressed.at < 1500 ? pressed : null);
export type Origin = ReturnType<typeof composeOrigin>;

const SMOOTH = 'cubic-bezier(0.22, 1, 0.36, 1)';
const isSheet = (box: Element) => box.classList.contains('mantine-Drawer-content');
const overlayOf = (box: Element) => box.closest('.mantine-Modal-root, .mantine-Drawer-root')?.querySelector('.mantine-Modal-overlay, .mantine-Drawer-overlay');

/** Transform that puts `box` over the button, shrunk to a small card. */
function atOrigin(box: HTMLElement, origin: Origin) {
  if (!origin) return 'translateY(24px) scale(0.92)';
  const b = box.getBoundingClientRect();
  // the button may have moved since (a resized window), or be gone (a menu entry)
  const o = origin.el.isConnected ? origin.el.getBoundingClientRect() : origin.rect;
  const dx = o.left + o.width / 2 - (b.left + b.width / 2);
  const dy = o.top + o.height / 2 - (b.top + b.height / 2);
  return `translate(${dx}px, ${dy}px) scale(0.08)`;
}

export function enterCompose(box: HTMLElement, origin: Origin) {
  if (calm()) return;
  overlayOf(box)?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 320, easing: 'ease-out' });
  if (isSheet(box)) {
    box.animate([{ transform: 'translateY(100%)' }, { transform: 'none' }], { duration: 480, easing: SMOOTH });
    return;
  }
  box.animate({ transform: [atOrigin(box, origin), 'none'] }, { duration: 460, easing: SMOOTH });
  box.animate({ opacity: [0, 1] }, { duration: 160, easing: 'ease-out' });
}

export type Leave = 'close' | 'send' | 'discard';

/** Plays the way out and resolves when the window can be removed. */
export function leaveCompose(box: HTMLElement | null, how: Leave, origin: Origin): Promise<void> {
  if (!box?.isConnected || calm()) return Promise.resolve();
  box.inert = true;
  const b = box.getBoundingClientRect();
  const [frames, duration]: [Keyframe[], number] =
    how === 'send'
      ? // a little step back, then off to the "Sending" note at the top
        [
          [
            { transform: 'none', opacity: 1, easing: 'cubic-bezier(0.3, 0, 0.6, 1)' },
            { transform: 'translateY(10px) scale(0.96)', opacity: 1, offset: 0.25, easing: 'cubic-bezier(0.6, 0, 0.3, 1)' },
            { opacity: 1, offset: 0.7 },
            { transform: `translate(${window.innerWidth / 2 - (b.left + b.width / 2)}px, ${40 - (b.top + b.height / 2)}px) scale(0.06)`, opacity: 0 },
          ],
          520,
        ]
      : how === 'discard'
        ? [[{ transform: 'none', opacity: 1 }, { transform: 'translateY(90px) scale(0.92) rotate(2deg)', opacity: 0 }], 280]
        : isSheet(box)
          ? [[{ transform: 'none' }, { transform: 'translateY(100%)' }], 300]
          : [[{ transform: 'none', opacity: 1 }, { opacity: 0.9, offset: 0.6 }, { transform: atOrigin(box, origin), opacity: 0 }], 300];
  const opts: KeyframeAnimationOptions = { duration, easing: how === 'send' ? 'linear' : 'cubic-bezier(0.5, 0, 0.75, 0.3)', fill: 'forwards' };
  box.animate(frames, opts);
  overlayOf(box)?.animate([{ opacity: 1 }, { opacity: 0 }], { duration, easing: 'ease-in', fill: 'forwards' });
  // a timer, because animations stand still in a hidden tab
  return new Promise((done) => setTimeout(done, duration));
}
