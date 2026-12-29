import { useCallback, useState, type ReactNode } from 'react';
import { Menu } from '@mantine/core';

export type CtxPos = { x: number; y: number };

/** Opens a floating menu at the pointer; call from onContextMenu. */
export function useContextMenu() {
  const [opened, setOpened] = useState(false);
  const [pos, setPos] = useState<CtxPos>({ x: 0, y: 0 });

  const open = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setPos({ x: e.clientX, y: e.clientY });
    setOpened(true);
  }, []);

  const close = useCallback(() => setOpened(false), []);

  return { opened, setOpened, pos, open, close };
}

/**
 * Mantine Menu anchored to a right-click position (same pattern as the message list).
 * Pass Menu.Item / Menu.Divider / Menu.Label as children.
 */
export function ContextMenu({
  opened,
  onChange,
  pos,
  width = 220,
  children,
}: {
  opened: boolean;
  onChange: (open: boolean) => void;
  pos: CtxPos;
  width?: number;
  children: ReactNode;
}) {
  return (
    <Menu
      opened={opened}
      onChange={onChange}
      position="bottom-start"
      offset={4}
      width={width}
      withinPortal
      middlewares={{ flip: true, shift: true }}
      transitionProps={{ transition: 'pop-top-left', duration: 200, exitDuration: 100, timingFunction: 'cubic-bezier(0.22, 1, 0.36, 1)' }}
    >
      <Menu.Target>
        <div className="pm-ctx-anchor" style={{ left: pos.x, top: pos.y }} aria-hidden />
      </Menu.Target>
      <Menu.Dropdown className="pm-ctx-menu">{children}</Menu.Dropdown>
    </Menu>
  );
}

/** True when the native browser menu should still appear (text fields, selection, etc.). */
export function allowNativeContextMenu(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const el = target.closest('input, textarea, select, [contenteditable="true"], [contenteditable=""], .ProseMirror');
  if (el) return true;
  const sel = window.getSelection();
  return !!sel && !sel.isCollapsed && sel.toString().trim().length > 0;
}
