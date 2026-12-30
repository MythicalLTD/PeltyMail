import { useEffect } from 'react';
import { useNavigate, useParams } from 'react-router';
import { useCompose } from './Compose';
import { useCurrentAccountId } from './Shell';

/** Global mail shortcuts when not typing in an input. */
export function KeyboardShortcuts() {
  const navigate = useNavigate();
  const compose = useCompose();
  const accountId = useCurrentAccountId();
  const { folder } = useParams();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === 'c' && accountId) {
        e.preventDefault();
        compose({ mode: 'new', accountId });
      }
      if (e.key === '/' && accountId) {
        e.preventDefault();
        const el = document.querySelector<HTMLInputElement>('input[placeholder="Search"], input[aria-label="Search"]');
        el?.focus();
      }
      if (e.key === 'g') {
        // wait for second key via session flag
        (window as unknown as { __pmG?: boolean }).__pmG = true;
        setTimeout(() => {
          (window as unknown as { __pmG?: boolean }).__pmG = false;
        }, 800);
        return;
      }
      const g = (window as unknown as { __pmG?: boolean }).__pmG;
      if (g && e.key === 'i' && accountId) {
        e.preventDefault();
        navigate(`/mail/${accountId}/INBOX`);
      }
      if (g && e.key === 'c') {
        e.preventDefault();
        navigate('/calendar');
      }
      if (g && e.key === 'k') {
        e.preventDefault();
        navigate('/contacts');
      }
      if (g && e.key === 't') {
        e.preventDefault();
        navigate('/tasks');
      }
      if (g && e.key === 'n') {
        e.preventDefault();
        navigate('/notes');
      }
      if (g && e.key === 'm') {
        e.preventDefault();
        navigate('/memos');
      }
      if (g && e.key === 's') {
        e.preventDefault();
        navigate('/settings');
      }
      void folder;
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [accountId, compose, navigate, folder]);

  return null;
}
