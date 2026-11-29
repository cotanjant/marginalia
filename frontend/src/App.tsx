import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  AgentEvent,
  ChatHistoryItem,
  Citation,
  NoteDocument,
  NoteMeta,
  PublicSettings,
  SearchHit,
  getSettings,
  listNotes,
  putSettings,
  readNote,
  reindexNotes,
  searchNotes,
  streamChat,
  SettingsUpdate,
} from './api';
import { MarkdownView, headingSlug } from './MarkdownView';
import { SettingsModal } from './SettingsModal';

interface ToolTraceItem {
  name: string;
  args: string;
  callIndex: number;
  maxCalls: number;
  summary?: string;
}

interface ChatTurn {
  id: string;
  question: string;
  answer: string;
  tools: ToolTraceItem[];
  citations: Citation[];
  streaming: boolean;
  error?: string;
}

type MobilePane = 'notes' | 'viewer' | 'chat';

export function App() {
  const [settings, setSettings] = useState<PublicSettings | null>(null);
  const [configured, setConfigured] = useState(false);
  const [notes, setNotes] = useState<NoteMeta[]>([]);
  const [activeNote, setActiveNote] = useState<NoteDocument | null>(null);
  const [targetHeading, setTargetHeading] = useState<string | null>(null);

  const [searchQuery, setSearchQuery] = useState('');
  const [searchHits, setSearchHits] = useState<SearchHit[] | null>(null);
  const [searching, setSearching] = useState(false);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [reindexing, setReindexing] = useState(false);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);
  const [mobilePane, setMobilePane] = useState<MobilePane>('notes');

  const [question, setQuestion] = useState('');
  const [turns, setTurns] = useState<ChatTurn[]>([]);
  const [chatBusy, setChatBusy] = useState(false);
  const abortRef = useRef<AbortController | null>(null);

  const loadWorkspace = useCallback(async () => {
    const [cfg, list] = await Promise.all([getSettings(), listNotes()]);
    setSettings(cfg);
    setConfigured(list.configured);
    setNotes(list.notes);
    if (list.notes.length > 0 && !activeNote) {
      const doc = await readNote(list.notes[0].id);
      setActiveNote(doc);
    }
  }, [activeNote]);

  useEffect(() => {
    loadWorkspace().catch((err) => {
      setStatusNotice(err instanceof Error ? err.message : 'Failed to load workspace');
    });
  }, [loadWorkspace]);

  // Debounced full-text / hybrid search
  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      setSearchHits(null);
      return;
    }
    const timer = window.setTimeout(async () => {
      setSearching(true);
      try {
        const hits = await searchNotes(trimmed, 15);
        setSearchHits(hits);
      } catch (err) {
        setStatusNotice(err instanceof Error ? err.message : 'Search failed');
      } finally {
        setSearching(false);
      }
    }, 180);
    return () => window.clearTimeout(timer);
  }, [searchQuery]);

  const openNote = async (noteId: string, heading?: string) => {
    try {
      const doc = await readNote(noteId);
      setActiveNote(doc);
      setTargetHeading(heading ?? null);
      setMobilePane('viewer');
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : `Could not open ${noteId}`);
    }
  };

  const handleSaveSettings = async (update: SettingsUpdate) => {
    const updated = await putSettings(update);
    setSettings(updated);
    const list = await listNotes();
    setConfigured(list.configured);
    setNotes(list.notes);
    if (list.notes.length > 0) {
      const doc = await readNote(list.notes[0].id);
      setActiveNote(doc);
      setTargetHeading(null);
    } else {
      setActiveNote(null);
    }
    setStatusNotice('Settings saved and notes indexed.');
  };

  const handleReindex = async () => {
    setReindexing(true);
    setStatusNotice(null);
    try {
      const report = await reindexNotes();
      const list = await listNotes();
      setNotes(list.notes);
      setStatusNotice(
        `Indexed ${report.indexed}, skipped ${report.skipped}, deleted ${report.deleted} (${report.total_chunks} chunks).`,
      );
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : 'Reindex failed');
    } finally {
      setReindexing(false);
    }
  };

  const handleAsk = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = question.trim();
    if (!trimmed || chatBusy) return;

    const history: ChatHistoryItem[] = [];
    for (const t of turns.slice(-4)) {
      if (t.question) history.push({ role: 'user', content: t.question });
      if (t.answer) history.push({ role: 'assistant', content: t.answer });
    }

    const turnId = `turn-${Date.now()}`;
    setTurns((prev) => [
      ...prev,
      {
        id: turnId,
        question: trimmed,
        answer: '',
        tools: [],
        citations: [],
        streaming: true,
      },
    ]);
    setQuestion('');
    setChatBusy(true);

    const controller = new AbortController();
    abortRef.current = controller;

    const onEvent = (evt: AgentEvent) => {
      setTurns((prev) =>
        prev.map((t) => {
          if (t.id !== turnId) return t;
          switch (evt.type) {
            case 'tool_call':
              return {
                ...t,
                tools: [
                  ...t.tools,
                  {
                    name: evt.name,
                    args: JSON.stringify(evt.args),
                    callIndex: evt.call_index,
                    maxCalls: evt.max_calls,
                  },
                ],
              };
            case 'tool_result': {
              const tools = [...t.tools];
              if (tools.length > 0) {
                const last = tools[tools.length - 1];
                tools[tools.length - 1] = { ...last, summary: evt.summary };
              }
              return { ...t, tools };
            }
            case 'delta':
              return { ...t, answer: t.answer + evt.text };
            case 'citations':
              return { ...t, citations: evt.citations };
            case 'done':
              return { ...t, streaming: false };
            case 'error':
              return { ...t, streaming: false, error: evt.message };
          }
        }),
      );
    };

    try {
      await streamChat(trimmed, history, onEvent, controller.signal);
      setTurns((prev) =>
        prev.map((t) => (t.id === turnId ? { ...t, streaming: false } : t)),
      );
    } catch (err) {
      if ((err as Error).name !== 'AbortError') {
        setTurns((prev) =>
          prev.map((t) =>
            t.id === turnId
              ? {
                  ...t,
                  streaming: false,
                  error: err instanceof Error ? err.message : 'Chat stream failed',
                }
              : t,
          ),
        );
      } else {
        setTurns((prev) =>
          prev.map((t) => (t.id === turnId ? { ...t, streaming: false } : t)),
        );
      }
    } finally {
      setChatBusy(false);
      abortRef.current = null;
    }
  };

  return (
    <div className="app-shell">
      <a className="skip-link" href="#main-workspace">
        Skip to workspace
      </a>

      <header className="topbar">
        <div className="topbar-left">
          <span className="brand-mark" aria-hidden="true" />
          <h1 className="brand-title">Marginalia</h1>
          <span className="vault-pill">
            {configured ? `${notes.length} markdown notes` : 'No folder selected'}
          </span>
        </div>

        <div className="topbar-actions">
          {statusNotice && (
            <span className="status-text" role="status">
              {statusNotice}
            </span>
          )}
          <button
            type="button"
            className="btn btn--secondary"
            onClick={handleReindex}
            disabled={!configured || reindexing}
          >
            {reindexing ? 'Indexing…' : 'Reindex notes'}
          </button>
          <button
            type="button"
            className="btn btn--primary"
            onClick={() => setSettingsOpen(true)}
          >
            Open settings
          </button>
        </div>
      </header>

      <nav className="mobile-tabs" aria-label="Workspace panes">
        <button
          type="button"
          className={`tab-btn ${mobilePane === 'notes' ? 'is-active' : ''}`}
          onClick={() => setMobilePane('notes')}
        >
          Notes ({notes.length})
        </button>
        <button
          type="button"
          className={`tab-btn ${mobilePane === 'viewer' ? 'is-active' : ''}`}
          onClick={() => setMobilePane('viewer')}
        >
          Reader
        </button>
        <button
          type="button"
          className={`tab-btn ${mobilePane === 'chat' ? 'is-active' : ''}`}
          onClick={() => setMobilePane('chat')}
        >
          Ask notes
        </button>
      </nav>

      <main id="main-workspace" className="workspace">
        {/* Column 1: Notes & Search */}
        <section
          className={`pane pane--sidebar ${mobilePane === 'notes' ? 'is-visible' : ''}`}
          aria-labelledby="sidebar-heading"
        >
          <div className="pane-header">
            <h2 id="sidebar-heading">Notes</h2>
          </div>

          <div className="search-box">
            <label htmlFor="note-search-input">Search notes</label>
            <input
              id="note-search-input"
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter by heading or text"
            />
          </div>

          <div className="pane-scroll">
            {!configured ? (
              <div className="empty-state">
                <p>Select a local folder of Markdown files to start browsing and searching.</p>
                <button
                  type="button"
                  className="btn btn--primary"
                  onClick={() => setSettingsOpen(true)}
                >
                  Choose notes folder
                </button>
              </div>
            ) : searchHits !== null ? (
              <ul className="item-list" aria-label="Search results">
                {searching && <li className="muted-item">Searching index…</li>}
                {!searching && searchHits.length === 0 && (
                  <li className="muted-item">No matching chunks found.</li>
                )}
                {searchHits.map((hit, idx) => (
                  <li key={`${hit.note_id}-${idx}`}>
                    <button
                      type="button"
                      className="note-btn"
                      onClick={() => openNote(hit.note_id, hit.heading)}
                    >
                      <span className="note-btn-title">{hit.note_id}</span>
                      <span className="note-btn-meta">{hit.heading}</span>
                      <span className="note-btn-snippet">{hit.snippet}</span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <ul className="item-list" aria-label="Markdown notes">
                {notes.length === 0 && (
                  <li className="muted-item">No .md files found in this folder.</li>
                )}
                {notes.map((n) => (
                  <li key={n.id}>
                    <button
                      type="button"
                      className={`note-btn ${activeNote?.id === n.id ? 'is-selected' : ''}`}
                      onClick={() => openNote(n.id)}
                    >
                      <span className="note-btn-title">{n.title}</span>
                      <span className="note-btn-meta">{n.id}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        {/* Column 2: Markdown Viewer */}
        <section
          className={`pane pane--viewer ${mobilePane === 'viewer' ? 'is-visible' : ''}`}
          aria-labelledby="viewer-heading"
        >
          <div className="pane-header">
            <h2 id="viewer-heading">{activeNote ? activeNote.id : 'Note reader'}</h2>
            {activeNote && activeNote.headings.length > 0 && (
              <span className="heading-count">{activeNote.headings.length} headings</span>
            )}
          </div>

          {activeNote && activeNote.headings.length > 1 && (
            <div className="outline-bar" aria-label="Headings in note">
              {activeNote.headings.map((h, i) => (
                <button
                  key={`${headingSlug(h)}-${i}`}
                  type="button"
                  className="outline-chip"
                  onClick={() => setTargetHeading(h)}
                >
                  {h}
                </button>
              ))}
            </div>
          )}

          <div className="pane-scroll viewer-scroll">
            {activeNote ? (
              <MarkdownView content={activeNote.content} highlightHeading={targetHeading} />
            ) : (
              <div className="empty-state">
                <p>
                  {configured
                    ? 'Choose a note from the sidebar or click a citation chip to inspect it here.'
                    : 'Configure your Markdown folder and chat provider in Settings to begin.'}
                </p>
              </div>
            )}
          </div>
        </section>

        {/* Column 3: Cited Margin Q&A */}
        <section
          className={`pane pane--chat ${mobilePane === 'chat' ? 'is-visible' : ''}`}
          aria-labelledby="chat-heading"
        >
          <div className="pane-header">
            <h2 id="chat-heading">Margin Q&amp;A</h2>
            <span className="heading-count">Read-only · max 5 tools</span>
          </div>

          <div className="pane-scroll chat-scroll">
            {turns.length === 0 ? (
              <div className="empty-state">
                <p>
                  Ask a question about your notes. Answers stream over SSE with clickable{' '}
                  <code>[note § heading]</code> citations.
                </p>
              </div>
            ) : (
              <div className="chat-thread">
                {turns.map((turn) => (
                  <article key={turn.id} className="chat-turn">
                    <div className="chat-q">{turn.question}</div>

                    {turn.tools.length > 0 && (
                      <details className="tool-trace" open={turn.streaming}>
                        <summary>
                          Tool calls ({turn.tools[turn.tools.length - 1].callIndex} /{' '}
                          {turn.tools[0].maxCalls})
                        </summary>
                        <ul className="tool-list">
                          {turn.tools.map((tool, ti) => (
                            <li key={ti}>
                              <code>{tool.name}</code>{' '}
                              <span className="tool-args">{tool.args}</span>
                              {tool.summary && (
                                <span className="tool-summary"> — {tool.summary}</span>
                              )}
                            </li>
                          ))}
                        </ul>
                      </details>
                    )}

                    {turn.answer && (
                      <div className="chat-a">
                        {renderAnswerWithCitations(turn.answer, openNote)}
                      </div>
                    )}

                    {turn.streaming && !turn.answer && (
                      <p className="muted-item">Inspecting notes…</p>
                    )}

                    {turn.error && (
                      <p className="error-banner" role="alert">
                        {turn.error}
                      </p>
                    )}

                    {turn.citations.length > 0 && (
                      <div className="citations-row" aria-label="Citations">
                        {turn.citations.map((c, ci) => (
                          <button
                            key={`${c.note}-${c.heading}-${ci}`}
                            type="button"
                            className="citation-chip"
                            onClick={() => openNote(c.note, c.heading)}
                          >
                            {c.note} § {c.heading}
                          </button>
                        ))}
                      </div>
                    )}
                  </article>
                ))}
              </div>
            )}
          </div>

          <form className="chat-composer" onSubmit={handleAsk}>
            <label htmlFor="chat-question-input">Ask your notes</label>
            <textarea
              id="chat-question-input"
              rows={2}
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey) {
                  e.preventDefault();
                  void handleAsk(e);
                }
              }}
              placeholder="What do my notes say about…"
            />
            <div className="composer-actions">
              {chatBusy ? (
                <button
                  type="button"
                  className="btn btn--secondary"
                  onClick={() => abortRef.current?.abort()}
                >
                  Stop answer
                </button>
              ) : (
                <button
                  type="submit"
                  className="btn btn--primary"
                  disabled={!question.trim() || !configured}
                >
                  Ask notes
                </button>
              )}
            </div>
          </form>
        </section>
      </main>

      <SettingsModal
        open={settingsOpen}
        settings={settings}
        onClose={() => setSettingsOpen(false)}
        onSave={handleSaveSettings}
      />
    </div>
  );
}

function renderAnswerWithCitations(
  text: string,
  onCiteClick: (note: string, heading: string) => void,
): React.ReactNode {
  const parts = text.split(/(\[[^\[\]\n]+?§[^\[\]\n]+?\])/g);
  return parts.map((part, idx) => {
    const m = /^\[([^\[\]\n]+?)§([^\[\]\n]+?)\]$/.exec(part);
    if (m) {
      const note = m[1].trim();
      const heading = m[2].trim();
      return (
        <button
          key={idx}
          type="button"
          className="inline-citation"
          onClick={() => onCiteClick(note, heading)}
        >
          [{note} § {heading}]
        </button>
      );
    }
    return <React.Fragment key={idx}>{part}</React.Fragment>;
  });
}

export default App;
