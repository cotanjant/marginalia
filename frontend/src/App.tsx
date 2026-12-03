import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  AgentEvent,
  ChatHistoryItem,
  Citation,
  NoteConflictError,
  NoteDocument,
  NoteMeta,
  PublicSettings,
  SearchHit,
  createNote,
  deleteNote,
  getSettings,
  listNotes,
  putSettings,
  readNote,
  reindexNotes,
  saveNote,
  searchNotes,
  streamChat,
  SettingsUpdate,
} from './api';
import { MarkdownView, headingSlug } from './MarkdownView';
import { SettingsModal } from './SettingsModal';
import {
  AppPlatform,
  getAppPlatform,
  getDefaultNotesDir,
  importMarkdownFiles,
  isDesktopApp,
  pickNativeFolder,
} from './desktop';
import { isLocalOllamaUrl } from './presets';

interface ToolTraceItem {
  name: string;
  rawArgs: Record<string, unknown>;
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
type ViewMode = 'read' | 'edit' | 'split';

export function App() {
  const [settings, setSettings] = useState<PublicSettings | null>(null);
  const [configured, setConfigured] = useState(false);
  const [notes, setNotes] = useState<NoteMeta[]>([]);
  const [activeNote, setActiveNote] = useState<NoteDocument | null>(null);
  const [targetHeading, setTargetHeading] = useState<string | null>(null);

  const [viewMode, setViewMode] = useState<ViewMode>('read');
  const [draftContent, setDraftContent] = useState('');
  const [savingNote, setSavingNote] = useState(false);
  const [conflictError, setConflictError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deletingNote, setDeletingNote] = useState(false);

  const [creatingNote, setCreatingNote] = useState(false);
  const [newNotePath, setNewNotePath] = useState('');
  const [creatingBusy, setCreatingBusy] = useState(false);

  const [searchQuery, setSearchQuery] = useState('');
  const [searchHits, setSearchHits] = useState<SearchHit[] | null>(null);
  const [searching, setSearching] = useState(false);

  const [platform, setPlatform] = useState<AppPlatform>(isDesktopApp() ? 'desktop' : 'web');
  const [importingNotes, setImportingNotes] = useState(false);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [reindexing, setReindexing] = useState(false);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);
  const [mobilePane, setMobilePane] = useState<MobilePane>('notes');

  const [question, setQuestion] = useState('');
  const [turns, setTurns] = useState<ChatTurn[]>([]);
  const [chatBusy, setChatBusy] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);

  const isDirty = activeNote !== null && draftContent !== activeNote.content;
  const isMobileNative = platform === 'android' || platform === 'ios';
  const aiReady = Boolean(
    settings?.chat.has_api_key || isLocalOllamaUrl(settings?.chat.base_url),
  );

  useEffect(() => {
    getAppPlatform().then(setPlatform).catch(() => {});
  }, []);

  useEffect(() => {
    if (!statusNotice) return;
    const timer = window.setTimeout(() => setStatusNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [statusNotice]);

  useEffect(() => {
    if (!isDirty) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [isDirty]);

  const loadWorkspace = useCallback(async () => {
    const [cfg, list] = await Promise.all([getSettings(), listNotes()]);
    setSettings(cfg);
    setConfigured(list.configured);
    setNotes(list.notes);
    if (list.notes.length > 0 && !activeNote) {
      const doc = await readNote(list.notes[0].id);
      setActiveNote(doc);
      setDraftContent(doc.content);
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

  const openNote = async (noteId: string, heading?: string, force = false) => {
    if (!force && isDirty && activeNote?.id !== noteId) {
      if (!window.confirm('You have unsaved changes. Discard them and switch notes?')) {
        return;
      }
    }
    try {
      const doc = await readNote(noteId);
      setActiveNote(doc);
      setDraftContent(doc.content);
      setConflictError(null);
      setConfirmDelete(false);
      setTargetHeading(heading ?? null);
      setMobilePane('viewer');
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : `Could not open ${noteId}`);
    }
  };

  const handleSaveNote = async (overwrite = false) => {
    if (!activeNote || savingNote) return;
    setSavingNote(true);
    setConflictError(null);
    try {
      const saved = await saveNote(
        activeNote.id,
        draftContent,
        overwrite ? undefined : activeNote.content_hash,
      );
      setActiveNote(saved);
      setDraftContent(saved.content);
      const list = await listNotes();
      setNotes(list.notes);
      setStatusNotice('Saved and indexed.');
    } catch (err) {
      if (err instanceof NoteConflictError) {
        setConflictError(err.message);
      } else {
        setStatusNotice(err instanceof Error ? err.message : 'Failed to save note');
      }
    } finally {
      setSavingNote(false);
    }
  };

  const handleCreateNote = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newNotePath.trim();
    if (!trimmed || creatingBusy) return;
    if (isDirty && !window.confirm('Discard unsaved changes in the current note?')) {
      return;
    }
    const normalized = trimmed.toLowerCase().endsWith('.md') ? trimmed : `${trimmed}.md`;
    const fileStem = (normalized.split('/').pop() ?? 'Untitled').replace(/\.md$/i, '');
    const initialTitle = fileStem.replace(/[-_]+/g, ' ').trim() || 'Untitled';
    setCreatingBusy(true);
    try {
      const created = await createNote(normalized, `# ${initialTitle}\n\n`);
      const list = await listNotes();
      setNotes(list.notes);
      setActiveNote(created);
      setDraftContent(created.content);
      setConflictError(null);
      setConfirmDelete(false);
      setTargetHeading(null);
      setViewMode('edit');
      setMobilePane('viewer');
      setCreatingNote(false);
      setNewNotePath('');
      setStatusNotice(`Created ${created.id}.`);
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : 'Failed to create note');
    } finally {
      setCreatingBusy(false);
    }
  };

  const handleDeleteNote = async () => {
    if (!activeNote || deletingNote) return;
    setDeletingNote(true);
    const deletedId = activeNote.id;
    try {
      await deleteNote(deletedId);
      const list = await listNotes();
      setNotes(list.notes);
      setConfirmDelete(false);
      setConflictError(null);
      setViewMode('read');
      if (list.notes.length > 0) {
        const nextDoc = await readNote(list.notes[0].id);
        setActiveNote(nextDoc);
        setDraftContent(nextDoc.content);
      } else {
        setActiveNote(null);
        setDraftContent('');
      }
      setStatusNotice(`Deleted ${deletedId}.`);
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : 'Failed to delete note');
    } finally {
      setDeletingNote(false);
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
      setDraftContent(doc.content);
      setTargetHeading(null);
    } else {
      setActiveNote(null);
      setDraftContent('');
    }
    setConflictError(null);
    setConfirmDelete(false);
    setStatusNotice('Settings saved and notes indexed.');
  };

  const handleQuickChooseFolder = async () => {
    if (!isDesktopApp()) {
      setSettingsOpen(true);
      return;
    }
    if (isMobileNative) {
      const defaultDir = await getDefaultNotesDir();
      if (!defaultDir) {
        setSettingsOpen(true);
        return;
      }
      try {
        await handleSaveSettings({ notes_dir: defaultDir });
      } catch (err) {
        setStatusNotice(err instanceof Error ? err.message : 'Could not initialize notes folder');
      }
      return;
    }
    const picked = await pickNativeFolder();
    if (!picked) return;
    try {
      await handleSaveSettings({ notes_dir: picked });
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : 'Could not open folder');
    }
  };

  const refreshAfterImport = useCallback(async () => {
    const list = await listNotes();
    setConfigured(list.configured);
    setNotes(list.notes);
    if (list.notes.length > 0 && !activeNote) {
      const doc = await readNote(list.notes[0].id);
      setActiveNote(doc);
      setDraftContent(doc.content);
    }
  }, [activeNote]);

  const handleImportNotes = async () => {
    if (importingNotes) return;
    setImportingNotes(true);
    try {
      const res = await importMarkdownFiles();
      if (!res) return;
      if (res.imported.length > 0) {
        await refreshAfterImport();
        const firstImported = res.imported[0];
        const doc = await readNote(firstImported);
        setActiveNote(doc);
        setDraftContent(doc.content);
        setConflictError(null);
        setConfirmDelete(false);
        setTargetHeading(null);
        setViewMode('read');
        setStatusNotice(
          `Imported ${res.imported.length} note${res.imported.length === 1 ? '' : 's'}.`,
        );
      } else if (res.skipped > 0) {
        setStatusNotice('No readable Markdown files were imported.');
      }
    } catch (err) {
      setStatusNotice(err instanceof Error ? err.message : 'Failed to import notes');
    } finally {
      setImportingNotes(false);
    }
  };

  const applyFormat = (prefix: string, suffix = '', placeholder = 'text') => {
    const el = editorRef.current;
    if (!el) return;
    const start = el.selectionStart ?? draftContent.length;
    const end = el.selectionEnd ?? draftContent.length;
    const selected = draftContent.slice(start, end) || placeholder;
    const next =
      draftContent.slice(0, start) + prefix + selected + suffix + draftContent.slice(end);
    setDraftContent(next);
    window.requestAnimationFrame(() => {
      el.focus();
      const selStart = start + prefix.length;
      el.setSelectionRange(selStart, selStart + selected.length);
    });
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
                    rawArgs: evt.args,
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
            {configured && (
              <div className="viewer-controls">
                {isMobileNative && (
                  <button
                    type="button"
                    className="btn btn--secondary btn--compact"
                    onClick={() => void handleImportNotes()}
                    disabled={importingNotes}
                  >
                    {importingNotes ? 'Importing…' : 'Import .md'}
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn--secondary btn--compact"
                  onClick={() => {
                    setCreatingNote((v) => !v);
                    setNewNotePath('');
                  }}
                >
                  {creatingNote ? 'Cancel' : 'New note'}
                </button>
              </div>
            )}
          </div>

          {creatingNote && (
            <form className="new-note-form" onSubmit={handleCreateNote}>
              <label htmlFor="new-note-input">New note path</label>
              <div className="input-action-row">
                <input
                  id="new-note-input"
                  type="text"
                  value={newNotePath}
                  onChange={(e) => setNewNotePath(e.target.value)}
                  placeholder="folder/note.md"
                  autoComplete="off"
                />
                <button
                  type="submit"
                  className="btn btn--primary btn--compact"
                  disabled={!newNotePath.trim() || creatingBusy}
                >
                  {creatingBusy ? 'Creating…' : 'Create'}
                </button>
              </div>
            </form>
          )}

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

        {/* Column 2: Markdown Viewer & Editor */}
        <section
          className={`pane pane--viewer ${mobilePane === 'viewer' ? 'is-visible' : ''}`}
          aria-labelledby="viewer-heading"
        >
          <div className="pane-header">
            <div className="viewer-title-group">
              <h2 id="viewer-heading">{activeNote ? activeNote.id : 'Note reader'}</h2>
              {isDirty && <span className="dirty-pill">Unsaved</span>}
            </div>

            {activeNote && (
              <div className="viewer-controls">
                <div className="mode-switch" role="group" aria-label="Editor view mode">
                  {(['read', 'edit', 'split'] as const).map((mode) => (
                    <button
                      key={mode}
                      type="button"
                      className={`mode-btn ${viewMode === mode ? 'is-active' : ''}`}
                      aria-pressed={viewMode === mode}
                      onClick={() => setViewMode(mode)}
                    >
                      {mode === 'read' ? 'Read' : mode === 'edit' ? 'Edit' : 'Split'}
                    </button>
                  ))}
                </div>

                {isDirty && (
                  <>
                    <button
                      type="button"
                      className="btn btn--secondary btn--compact"
                      onClick={() => {
                        setDraftContent(activeNote.content);
                        setConflictError(null);
                      }}
                      disabled={savingNote}
                    >
                      Discard
                    </button>
                    <button
                      type="button"
                      className="btn btn--primary btn--compact"
                      onClick={() => void handleSaveNote(false)}
                      disabled={savingNote}
                    >
                      {savingNote ? 'Saving…' : 'Save note'}
                    </button>
                  </>
                )}

                <button
                  type="button"
                  className="btn btn--secondary btn--compact"
                  onClick={() => setConfirmDelete((v) => !v)}
                  disabled={deletingNote}
                >
                  Delete
                </button>
              </div>
            )}
          </div>

          {confirmDelete && activeNote && (
            <div className="delete-confirm-bar" role="alert">
              <span>Delete {activeNote.id} from disk?</span>
              <div className="viewer-controls">
                <button
                  type="button"
                  className="btn btn--secondary btn--compact"
                  onClick={() => setConfirmDelete(false)}
                  disabled={deletingNote}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="btn btn--danger btn--compact"
                  onClick={() => void handleDeleteNote()}
                  disabled={deletingNote}
                >
                  {deletingNote ? 'Deleting…' : 'Confirm delete'}
                </button>
              </div>
            </div>
          )}

          {conflictError && activeNote && (
            <div className="conflict-bar" role="alert">
              <span>{conflictError}</span>
              <div className="viewer-controls">
                <button
                  type="button"
                  className="btn btn--secondary btn--compact"
                  onClick={() => void openNote(activeNote.id, undefined, true)}
                >
                  Reload from disk
                </button>
                <button
                  type="button"
                  className="btn btn--primary btn--compact"
                  onClick={() => void handleSaveNote(true)}
                  disabled={savingNote}
                >
                  Overwrite anyway
                </button>
              </div>
            </div>
          )}

          {activeNote && viewMode === 'read' && activeNote.headings.length > 1 && (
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

          <div
            className={`pane-scroll viewer-scroll ${
              activeNote && viewMode !== 'read' ? 'viewer-scroll--editing' : ''
            }`}
          >
            {!activeNote ? (
              !configured ? (
                <div className="onboarding-card">
                  <h3>Get started in two quick steps</h3>
                  <p className="muted-note">
                    Your notes stay as plain Markdown files on your device—nothing leaves your
                    computer except questions you ask your chosen AI.
                  </p>
                  <ol className="onboarding-steps">
                    <li>
                      <div className="step-text">
                        <strong>1. Pick your Markdown notes folder</strong>
                        <span>Browse to any existing folder of .md files (or an empty folder to start fresh).</span>
                      </div>
                      <button
                        type="button"
                        className="btn btn--primary"
                        onClick={() => void handleQuickChooseFolder()}
                      >
                        Choose folder
                      </button>
                    </li>
                    <li>
                      <div className="step-text">
                        <strong>2. Connect an AI provider</strong>
                        <span>
                          {aiReady
                            ? `Ready (${settings?.chat.model ?? 'configured'}).`
                            : 'Choose OpenAI, Google Gemini, Anthropic Claude, or local Ollama.'}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="btn btn--secondary"
                        onClick={() => setSettingsOpen(true)}
                      >
                        {aiReady ? 'Review AI settings' : 'Set up AI'}
                      </button>
                    </li>
                  </ol>
                </div>
              ) : (
                <div className="empty-state">
                  <p>Choose a note from the sidebar, create a new note, or click a citation chip.</p>
                </div>
              )
            ) : viewMode === 'read' ? (
              <MarkdownView content={activeNote.content} highlightHeading={targetHeading} />
            ) : (
              <>
                <div className="format-toolbar" role="toolbar" aria-label="Markdown formatting">
                  <div className="viewer-controls">
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('## ', '', 'Heading')}
                    >
                      H2
                    </button>
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('**', '**', 'bold text')}
                    >
                      Bold
                    </button>
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('*', '*', 'italic text')}
                    >
                      Italic
                    </button>
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('\n- ', '', 'List item')}
                    >
                      List
                    </button>
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('`', '`', 'code')}
                    >
                      Code
                    </button>
                    <button
                      type="button"
                      className="fmt-btn"
                      onClick={() => applyFormat('\n> ', '', 'Quote')}
                    >
                      Quote
                    </button>
                  </div>
                  <span className="shortcut-hint">Ctrl+S to save</span>
                </div>

                {viewMode === 'edit' ? (
                  <div className="editor-wrap">
                    <label className="sr-only" htmlFor="note-editor-textarea">
                      Markdown note content
                    </label>
                    <textarea
                      ref={editorRef}
                      id="note-editor-textarea"
                      className="note-editor"
                      value={draftContent}
                      onChange={(e) => setDraftContent(e.target.value)}
                      onKeyDown={(e) => {
                        if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
                          e.preventDefault();
                          if (isDirty) void handleSaveNote(false);
                        }
                      }}
                    />
                  </div>
                ) : (
                  <div className="split-editor">
                    <div className="editor-wrap">
                      <label className="sr-only" htmlFor="note-editor-textarea">
                        Markdown note content
                      </label>
                      <textarea
                        ref={editorRef}
                        id="note-editor-textarea"
                        className="note-editor"
                        value={draftContent}
                        onChange={(e) => setDraftContent(e.target.value)}
                        onKeyDown={(e) => {
                          if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
                            e.preventDefault();
                            if (isDirty) void handleSaveNote(false);
                          }
                        }}
                      />
                    </div>
                    <div className="split-preview">
                      <MarkdownView content={draftContent} highlightHeading={targetHeading} />
                    </div>
                  </div>
                )}
              </>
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
            <span className="heading-count">Read-only · max 5 steps</span>
          </div>

          <div className="pane-scroll chat-scroll">
            {configured && !aiReady && (
              <div className="setup-nudge">
                <span>Connect an AI provider to ask questions about your notes.</span>
                <button
                  type="button"
                  className="btn btn--secondary btn--compact"
                  onClick={() => setSettingsOpen(true)}
                >
                  Set up AI
                </button>
              </div>
            )}

            {turns.length === 0 ? (
              <div className="empty-state">
                <p>
                  Ask a question about your notes. Answers stream live with clickable{' '}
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
                          Note lookups ({turn.tools[turn.tools.length - 1].callIndex} /{' '}
                          {turn.tools[0].maxCalls})
                        </summary>
                        <ul className="tool-list">
                          {turn.tools.map((tool, ti) => (
                            <li key={ti}>
                              <span>{formatToolLabel(tool)}</span>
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
        onNotesImported={refreshAfterImport}
      />
    </div>
  );
}

function formatToolLabel(tool: ToolTraceItem): string {
  if (tool.name === 'search_notes') {
    const q = typeof tool.rawArgs.query === 'string' ? tool.rawArgs.query.trim() : '';
    if (!q || q === '*') return 'Listed vault notes';
    return `Searched notes for “${q}”`;
  }
  if (tool.name === 'read_note') {
    const id = typeof tool.rawArgs.id === 'string' ? tool.rawArgs.id.trim() : '';
    return id ? `Opened ${id}` : 'Opened note';
  }
  return tool.name;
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
