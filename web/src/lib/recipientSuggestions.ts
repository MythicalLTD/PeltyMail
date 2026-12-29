type Contact = { email: string; name: string | null };

/** Never hand the full directory to the combobox. Prefer recent contacts on duplicates. */
export function recipientSuggestions(query: string, contacts: readonly Contact[], directory: readonly [string, string][]) {
  const needle = query.trim().toLowerCase();
  const seen = new Set<string>();
  const matches: { value: string; label: string }[] = [];
  const add = (name: string | null, email: string) => {
    const key = email.toLowerCase();
    if (!key || seen.has(key) || !(key.includes(needle) || name?.toLowerCase().includes(needle))) return;
    seen.add(key);
    matches.push({ value: email, label: name ? `${name} <${email}>` : email });
  };
  for (const { name, email } of contacts) {
    add(name, email);
    if (matches.length === 6) return matches;
  }
  if (needle) for (const [name, email] of directory) {
    add(name, email);
    if (matches.length === 6) break;
  }
  return matches;
}
