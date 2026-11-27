import { useEffect, useRef } from 'react';
import { useMantineColorScheme } from '@mantine/core';
import { usePrefs, useSavePrefs } from '../hooks/data';
import { cachePrefsLocally, collectLocalPrefs, markPrefsSynced, prefsSynced } from '../lib/userPrefs';

/**
 * Keeps server-side UI preferences and this browser in step.
 * - First run in a browser: uploads what it used to keep only locally (theme, sidebar
 *   width, collapsed accounts, last account, dismissed hints), so nothing is lost.
 * - After that the server wins: theme is applied and the local cache refreshed.
 */
export function PrefsSync() {
  const { data: prefs } = usePrefs();
  const save = useSavePrefs();
  const { colorScheme, setColorScheme } = useMantineColorScheme();
  const migrating = useRef(false);

  useEffect(() => {
    if (!prefs || migrating.current) return;
    if (!prefsSynced()) {
      migrating.current = true;
      save(collectLocalPrefs(colorScheme))
        .then(() => markPrefsSynced())
        .catch(() => {
          /* try again on the next load */
        })
        .finally(() => {
          migrating.current = false;
        });
      return;
    }
    if (prefs.theme && prefs.theme !== colorScheme) setColorScheme(prefs.theme);
    cachePrefsLocally(prefs);
    // colorScheme is deliberately not a dependency: a local change is saved by the
    // Appearance page; this only reacts to what the server says.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [prefs]);

  return null;
}
