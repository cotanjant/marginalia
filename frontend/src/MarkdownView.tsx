import React, { useEffect, useRef } from 'react';

interface MarkdownViewProps {
  content: string;
  highlightHeading?: string | null;
}

export function headingSlug(raw: string): string {
  const leaf = raw.includes('>') ? raw.split('>').pop() ?? raw : raw;
  return leaf
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9\s-]/g, '')
    .replace(/\s+/g, '-')
    .replace(/-+/g, '-');
}

type Block =
  | { type: 'heading'; level: number; text: string; id: string }
  | { type: 'code'; lang: string; code: string }
  | { type: 'blockquote'; lines: string[] }
  | { type: 'ul'; items: string[] }
  | { type: 'ol'; items: string[] }
  | { type: 'hr' }
  | { type: 'paragraph'; text: string };

function parseBlocks(markdown: string): Block[] {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const blocks: Block[] = [];
  const usedIds = new Map<string, number>();

  const uniqueSlug = (text: string) => {
    const base = headingSlug(text) || 'section';
    const count = usedIds.get(base) ?? 0;
    usedIds.set(base, count + 1);
    return count === 0 ? base : `${base}-${count}`;
  };

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // Fenced code block
    if (trimmed.startsWith('```') || trimmed.startsWith('~~~')) {
      const fence = trimmed.slice(0, 3);
      const lang = trimmed.slice(3).trim();
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].trimStart().startsWith(fence)) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      blocks.push({ type: 'code', lang, code: codeLines.join('\n') });
      continue;
    }

    // Horizontal rule
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push({ type: 'hr' });
      i += 1;
      continue;
    }

    // ATX Heading
    const hMatch = /^(#{1,6})\s+(.+?)\s*#*$/.exec(trimmed);
    if (hMatch) {
      const level = hMatch[1].length;
      const text = hMatch[2].trim();
      blocks.push({ type: 'heading', level, text, id: uniqueSlug(text) });
      i += 1;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith('>')) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].trimStart().startsWith('>')) {
        quoteLines.push(lines[i].trimStart().replace(/^>\s?/, ''));
        i += 1;
      }
      blocks.push({ type: 'blockquote', lines: quoteLines });
      continue;
    }

    // Unordered list
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test(lines[i].trimStart())) {
        items.push(lines[i].trimStart().replace(/^[-*+]\s+/, ''));
        i += 1;
      }
      blocks.push({ type: 'ul', items });
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trimStart())) {
        items.push(lines[i].trimStart().replace(/^\d+\.\s+/, ''));
        i += 1;
      }
      blocks.push({ type: 'ol', items });
      continue;
    }

    // Paragraph
    const paraLines: string[] = [];
    while (i < lines.length) {
      const cur = lines[i];
      const curTrim = cur.trim();
      if (
        !curTrim ||
        curTrim.startsWith('```') ||
        curTrim.startsWith('~~~') ||
        /^(#{1,6})\s+/.test(curTrim) ||
        curTrim.startsWith('>') ||
        /^[-*+]\s+/.test(curTrim) ||
        /^\d+\.\s+/.test(curTrim) ||
        /^(-{3,}|\*{3,}|_{3,})$/.test(curTrim)
      ) {
        break;
      }
      paraLines.push(cur);
      i += 1;
    }
    blocks.push({ type: 'paragraph', text: paraLines.join(' ') });
  }

  return blocks;
}

function renderInline(text: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*]+\*|\[([^\]]+)\]\(([^)]+)\))/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let key = 0;

  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }
    const token = match[0];
    if (token.startsWith('`')) {
      nodes.push(<code key={key++}>{token.slice(1, -1)}</code>);
    } else if (token.startsWith('**')) {
      nodes.push(<strong key={key++}>{token.slice(2, -2)}</strong>);
    } else if (token.startsWith('*')) {
      nodes.push(<em key={key++}>{token.slice(1, -1)}</em>);
    } else if (match[2] && match[3]) {
      const href = match[3].trim();
      const safe = /^https?:\/\//i.test(href);
      if (safe) {
        nodes.push(
          <a key={key++} href={href} target="_blank" rel="noreferrer noopener">
            {match[2]}
          </a>,
        );
      } else {
        nodes.push(match[2]);
      }
    }
    lastIndex = tokenRe.lastIndex;
  }

  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }
  return nodes;
}

export const MarkdownView: React.FC<MarkdownViewProps> = ({ content, highlightHeading }) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const targetSlug = highlightHeading ? headingSlug(highlightHeading) : null;

  useEffect(() => {
    if (!targetSlug || !containerRef.current) return;
    const el = containerRef.current.querySelector<HTMLElement>(
      `[data-heading-slug="${CSS.escape(targetSlug)}"]`,
    );
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
  }, [targetSlug, content]);

  const blocks = parseBlocks(content);

  return (
    <div className="markdown-body" ref={containerRef}>
      {blocks.map((block, idx) => {
        switch (block.type) {
          case 'heading': {
            const isTarget = targetSlug !== null && block.id === targetSlug;
            const cls = isTarget ? 'md-heading md-heading--highlight' : 'md-heading';
            const Tag = `h${Math.min(6, Math.max(2, block.level))}` as
              | 'h2'
              | 'h3'
              | 'h4'
              | 'h5'
              | 'h6';
            return (
              <Tag
                key={idx}
                id={block.id}
                data-heading-slug={headingSlug(block.text)}
                className={cls}
              >
                {renderInline(block.text)}
              </Tag>
            );
          }
          case 'code':
            return (
              <pre key={idx} className="md-pre">
                <code data-lang={block.lang || undefined}>{block.code}</code>
              </pre>
            );
          case 'blockquote':
            return (
              <blockquote key={idx} className="md-quote">
                {block.lines.map((l, li) => (
                  <p key={li}>{renderInline(l)}</p>
                ))}
              </blockquote>
            );
          case 'ul':
            return (
              <ul key={idx} className="md-list">
                {block.items.map((item, ii) => (
                  <li key={ii}>{renderInline(item)}</li>
                ))}
              </ul>
            );
          case 'ol':
            return (
              <ol key={idx} className="md-list">
                {block.items.map((item, ii) => (
                  <li key={ii}>{renderInline(item)}</li>
                ))}
              </ol>
            );
          case 'hr':
            return <hr key={idx} className="md-hr" />;
          case 'paragraph':
            return <p key={idx}>{renderInline(block.text)}</p>;
        }
      })}
    </div>
  );
};
