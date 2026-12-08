import { useMemo } from 'react';
import { looksLikeMarkdown, renderMarkdown } from '../lib/markdown';

/** Renders markdown as sanitized HTML. Falls back to plain pre-wrapped text when it doesn't look like MD. */
export function Markdown({
  source,
  className,
  force = false,
}: {
  source: string;
  className?: string;
  /** Always parse as markdown (release notes, docs). */
  force?: boolean;
}) {
  const html = useMemo(() => {
    if (!source) return '';
    if (force || looksLikeMarkdown(source)) return renderMarkdown(source);
    return '';
  }, [source, force]);

  if (!source) return null;
  if (html) {
    return <div className={`pm-md ${className ?? ''}`.trim()} dangerouslySetInnerHTML={{ __html: html }} />;
  }
  return (
    <div className={`pm-md pm-md-plain ${className ?? ''}`.trim()} style={{ whiteSpace: 'pre-wrap' }}>
      {source}
    </div>
  );
}
