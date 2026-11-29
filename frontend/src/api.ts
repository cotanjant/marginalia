import { getDesktopApiBase, isDesktopApp } from './desktop';

export type ChatProviderKind = 'openai_compatible' | 'anthropic';
export type EmbeddingProviderKind = 'none' | 'openai_compatible';

export interface NoteMeta {
  id: string;
  title: string;
  size: number;
  mtime_secs: number;
  content_hash: string;
}

export interface NotesListResponse {
  configured: boolean;
  notes: NoteMeta[];
}

export interface NoteDocument {
  id: string;
  title: string;
  content: string;
  headings: string[];
  content_hash: string;
}

export class NoteConflictError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'NoteConflictError';
  }
}

export interface SearchHit {
  note_id: string;
  heading: string;
  snippet: string;
  content: string;
  score: number;
}

export interface ReindexReport {
  indexed: number;
  skipped: number;
  deleted: number;
  total_chunks: number;
}

export interface PublicChatConfig {
  provider: ChatProviderKind;
  base_url: string;
  model: string;
  has_api_key: boolean;
}

export interface PublicEmbeddingConfig {
  provider: EmbeddingProviderKind;
  base_url: string;
  model: string;
  has_api_key: boolean;
}

export interface PublicSettings {
  notes_dir: string | null;
  chat: PublicChatConfig;
  embedding: PublicEmbeddingConfig;
}

export interface ProviderUpdate<K> {
  provider?: K;
  base_url?: string;
  model?: string;
  api_key?: string;
  clear_api_key?: boolean;
}

export interface SettingsUpdate {
  notes_dir?: string;
  chat?: ProviderUpdate<ChatProviderKind>;
  embedding?: ProviderUpdate<EmbeddingProviderKind>;
}

export interface Citation {
  note: string;
  heading: string;
}

export interface ChatHistoryItem {
  role: 'user' | 'assistant';
  content: string;
}

export type AgentEvent =
  | {
      type: 'tool_call';
      name: string;
      args: Record<string, unknown>;
      call_index: number;
      max_calls: number;
    }
  | {
      type: 'tool_result';
      name: string;
      summary: string;
      citations: Citation[];
    }
  | {
      type: 'delta';
      text: string;
    }
  | {
      type: 'citations';
      citations: Citation[];
    }
  | {
      type: 'done';
      tool_calls: number;
    }
  | {
      type: 'error';
      message: string;
    };

let apiBasePromise: Promise<string> | null = null;

export async function getApiBase(): Promise<string> {
  if (!isDesktopApp()) return '';
  if (!apiBasePromise) {
    apiBasePromise = getDesktopApiBase().catch(() => '');
  }
  return apiBasePromise;
}

async function apiFetch(path: string, init?: RequestInit): Promise<Response> {
  const base = await getApiBase();
  return fetch(`${base}${path}`, init);
}

async function parseJsonOrThrow<T>(res: Response): Promise<T> {
  if (!res.ok) {
    let message = `Request failed (${res.status})`;
    try {
      const body = (await res.json()) as { error?: string };
      if (body.error) message = body.error;
    } catch {
      // keep HTTP status fallback
    }
    throw new Error(message);
  }
  return (await res.json()) as T;
}

export async function listNotes(): Promise<NotesListResponse> {
  const res = await apiFetch('/api/notes');
  return parseJsonOrThrow<NotesListResponse>(res);
}

function encodeNotePath(noteId: string): string {
  return noteId
    .split('/')
    .map((seg) => encodeURIComponent(seg))
    .join('/');
}

export async function readNote(noteId: string): Promise<NoteDocument> {
  const res = await apiFetch(`/api/notes/${encodeNotePath(noteId)}`);
  return parseJsonOrThrow<NoteDocument>(res);
}

export async function createNote(id: string, content: string): Promise<NoteDocument> {
  const res = await apiFetch('/api/notes', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id, content }),
  });
  return parseJsonOrThrow<NoteDocument>(res);
}

export async function saveNote(
  id: string,
  content: string,
  expectedHash?: string,
): Promise<NoteDocument> {
  const res = await apiFetch(`/api/notes/${encodeNotePath(id)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      content,
      ...(expectedHash !== undefined ? { expected_hash: expectedHash } : {}),
    }),
  });
  if (res.status === 409) {
    let msg = 'Note was modified externally on disk.';
    try {
      const body = (await res.json()) as { error?: string };
      if (body.error) msg = body.error;
    } catch {
      // keep default message
    }
    throw new NoteConflictError(msg);
  }
  return parseJsonOrThrow<NoteDocument>(res);
}

export async function deleteNote(id: string): Promise<void> {
  const res = await apiFetch(`/api/notes/${encodeNotePath(id)}`, {
    method: 'DELETE',
  });
  await parseJsonOrThrow<{ deleted: string }>(res);
}

export async function searchNotes(query: string, limit = 15): Promise<SearchHit[]> {
  const params = new URLSearchParams({ q: query, limit: String(limit) });
  const res = await apiFetch(`/api/search?${params.toString()}`);
  const data = await parseJsonOrThrow<{ hits: SearchHit[] }>(res);
  return data.hits;
}

export async function reindexNotes(): Promise<ReindexReport> {
  const res = await apiFetch('/api/reindex', { method: 'POST' });
  return parseJsonOrThrow<ReindexReport>(res);
}

export async function getSettings(): Promise<PublicSettings> {
  const res = await apiFetch('/api/settings');
  return parseJsonOrThrow<PublicSettings>(res);
}

export async function putSettings(update: SettingsUpdate): Promise<PublicSettings> {
  const res = await apiFetch('/api/settings', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(update),
  });
  return parseJsonOrThrow<PublicSettings>(res);
}

export interface TestConnectionResult {
  ok: boolean;
  message: string;
}

export async function testConnection(payload: {
  target: 'chat' | 'embedding';
  chat?: ProviderUpdate<ChatProviderKind>;
  embedding?: ProviderUpdate<EmbeddingProviderKind>;
}): Promise<TestConnectionResult> {
  const res = await apiFetch('/api/settings/test', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  return parseJsonOrThrow<TestConnectionResult>(res);
}

export async function streamChat(
  question: string,
  history: ChatHistoryItem[],
  onEvent: (evt: AgentEvent) => void,
  signal?: AbortSignal,
): Promise<void> {
  const res = await apiFetch('/api/chat', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ question, history }),
    signal,
  });

  if (!res.ok) {
    await parseJsonOrThrow(res);
  }
  if (!res.body) {
    throw new Error('Streaming response body unavailable');
  }

  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';

  const flushBlock = (block: string) => {
    const trimmed = block.trim();
    if (!trimmed) return;
    const dataLines: string[] = [];
    for (const line of trimmed.split('\n')) {
      if (line.startsWith('data:')) {
        dataLines.push(line.slice(5).trim());
      }
    }
    if (dataLines.length === 0) return;
    const raw = dataLines.join('\n');
    try {
      const parsed = JSON.parse(raw) as AgentEvent;
      onEvent(parsed);
    } catch {
      // Ignore keep-alive comments or malformed chunks
    }
  };

  while (true) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, '\n');

    let sepIdx = buffer.indexOf('\n\n');
    while (sepIdx !== -1) {
      const block = buffer.slice(0, sepIdx);
      buffer = buffer.slice(sepIdx + 2);
      flushBlock(block);
      sepIdx = buffer.indexOf('\n\n');
    }
  }

  buffer += decoder.decode().replace(/\r\n/g, '\n');
  if (buffer.trim()) {
    flushBlock(buffer);
  }
}
