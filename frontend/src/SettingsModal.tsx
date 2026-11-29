import React, { useEffect, useState } from 'react';
import {
  ChatProviderKind,
  EmbeddingProviderKind,
  PublicSettings,
  SettingsUpdate,
} from './api';

interface SettingsModalProps {
  open: boolean;
  settings: PublicSettings | null;
  onClose: () => void;
  onSave: (update: SettingsUpdate) => Promise<void>;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  settings,
  onClose,
  onSave,
}) => {
  const [notesDir, setNotesDir] = useState('');
  const [chatProvider, setChatProvider] = useState<ChatProviderKind>('openai_compatible');
  const [chatBaseUrl, setChatBaseUrl] = useState('https://api.openai.com/v1');
  const [chatModel, setChatModel] = useState('gpt-4o-mini');
  const [chatApiKey, setChatApiKey] = useState('');
  const [clearChatKey, setClearChatKey] = useState(false);

  const [embProvider, setEmbProvider] = useState<EmbeddingProviderKind>('none');
  const [embBaseUrl, setEmbBaseUrl] = useState('https://api.openai.com/v1');
  const [embModel, setEmbModel] = useState('text-embedding-3-small');
  const [embApiKey, setEmbApiKey] = useState('');
  const [clearEmbKey, setClearEmbKey] = useState(false);

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !settings) return;
    setNotesDir(settings.notes_dir ?? '');
    setChatProvider(settings.chat.provider);
    setChatBaseUrl(settings.chat.base_url);
    setChatModel(settings.chat.model);
    setChatApiKey('');
    setClearChatKey(false);

    setEmbProvider(settings.embedding.provider);
    setEmbBaseUrl(settings.embedding.base_url);
    setEmbModel(settings.embedding.model);
    setEmbApiKey('');
    setClearEmbKey(false);
    setError(null);
  }, [open, settings]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const payload: SettingsUpdate = {
        notes_dir: notesDir.trim(),
        chat: {
          provider: chatProvider,
          base_url: chatBaseUrl.trim(),
          model: chatModel.trim(),
          ...(clearChatKey
            ? { clear_api_key: true }
            : chatApiKey.trim()
              ? { api_key: chatApiKey.trim() }
              : {}),
        },
        embedding: {
          provider: embProvider,
          base_url: embBaseUrl.trim(),
          model: embModel.trim(),
          ...(clearEmbKey
            ? { clear_api_key: true }
            : embApiKey.trim()
              ? { api_key: embApiKey.trim() }
              : {}),
        },
      };
      await onSave(payload);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save settings');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="modal-backdrop" role="presentation" onClick={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-title"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <h2 id="settings-title">Workspace and provider settings</h2>
          <button type="button" className="btn btn--secondary" onClick={onClose}>
            Close dialog
          </button>
        </div>

        <form onSubmit={handleSubmit} className="settings-form">
          <p className="muted-note">
            API keys stay inside the local backend configuration file and are never sent back to the
            browser.
          </p>

          <fieldset className="settings-group">
            <legend>Markdown notes folder</legend>
            <div className="field">
              <label htmlFor="notes-dir-input">Folder path</label>
              <input
                id="notes-dir-input"
                type="text"
                value={notesDir}
                onChange={(e) => setNotesDir(e.target.value)}
                placeholder="/home/user/notes"
                autoComplete="off"
              />
            </div>
          </fieldset>

          <fieldset className="settings-group">
            <legend>Chat model provider</legend>
            <div className="field-row">
              <div className="field">
                <label htmlFor="chat-provider-select">Provider</label>
                <select
                  id="chat-provider-select"
                  value={chatProvider}
                  onChange={(e) => {
                    const next = e.target.value as ChatProviderKind;
                    setChatProvider(next);
                    if (next === 'anthropic' && chatBaseUrl.includes('openai.com')) {
                      setChatBaseUrl('https://api.anthropic.com');
                      setChatModel('claude-sonnet-4-5');
                    } else if (
                      next === 'openai_compatible' &&
                      chatBaseUrl.includes('anthropic.com')
                    ) {
                      setChatBaseUrl('https://api.openai.com/v1');
                      setChatModel('gpt-4o-mini');
                    }
                  }}
                >
                  <option value="openai_compatible">OpenAI-compatible</option>
                  <option value="anthropic">Anthropic</option>
                </select>
              </div>
              <div className="field">
                <label htmlFor="chat-model-input">Chat model</label>
                <input
                  id="chat-model-input"
                  type="text"
                  value={chatModel}
                  onChange={(e) => setChatModel(e.target.value)}
                />
              </div>
            </div>
            <div className="field">
              <label htmlFor="chat-base-url">Chat base URL</label>
              <input
                id="chat-base-url"
                type="url"
                value={chatBaseUrl}
                onChange={(e) => setChatBaseUrl(e.target.value)}
              />
            </div>
            <div className="field">
              <div className="label-row">
                <label htmlFor="chat-api-key">Chat API key</label>
                {settings?.chat.has_api_key && !clearChatKey && (
                  <span className="status-pill">Saved on backend</span>
                )}
              </div>
              <div className="input-action-row">
                <input
                  id="chat-api-key"
                  type="password"
                  value={chatApiKey}
                  onChange={(e) => {
                    setChatApiKey(e.target.value);
                    setClearChatKey(false);
                  }}
                  placeholder={
                    settings?.chat.has_api_key
                      ? 'Leave blank to keep saved key'
                      : 'Enter chat API key'
                  }
                  autoComplete="off"
                />
                {settings?.chat.has_api_key && (
                  <button
                    type="button"
                    className="btn btn--secondary"
                    onClick={() => {
                      setChatApiKey('');
                      setClearChatKey((v) => !v);
                    }}
                  >
                    {clearChatKey ? 'Keep key' : 'Clear key'}
                  </button>
                )}
              </div>
            </div>
          </fieldset>

          <fieldset className="settings-group">
            <legend>Embedding provider (separate)</legend>
            <div className="field-row">
              <div className="field">
                <label htmlFor="emb-provider-select">Provider</label>
                <select
                  id="emb-provider-select"
                  value={embProvider}
                  onChange={(e) => setEmbProvider(e.target.value as EmbeddingProviderKind)}
                >
                  <option value="none">Disabled (SQLite FTS5 only)</option>
                  <option value="openai_compatible">OpenAI-compatible</option>
                </select>
              </div>
              <div className="field">
                <label htmlFor="emb-model-input">Embedding model</label>
                <input
                  id="emb-model-input"
                  type="text"
                  value={embModel}
                  onChange={(e) => setEmbModel(e.target.value)}
                  disabled={embProvider === 'none'}
                />
              </div>
            </div>
            <div className="field">
              <label htmlFor="emb-base-url">Embedding base URL</label>
              <input
                id="emb-base-url"
                type="url"
                value={embBaseUrl}
                onChange={(e) => setEmbBaseUrl(e.target.value)}
                disabled={embProvider === 'none'}
              />
            </div>
            <div className="field">
              <div className="label-row">
                <label htmlFor="emb-api-key">Embedding API key</label>
                {settings?.embedding.has_api_key && !clearEmbKey && (
                  <span className="status-pill">Saved on backend</span>
                )}
              </div>
              <div className="input-action-row">
                <input
                  id="emb-api-key"
                  type="password"
                  value={embApiKey}
                  onChange={(e) => {
                    setEmbApiKey(e.target.value);
                    setClearEmbKey(false);
                  }}
                  placeholder={
                    settings?.embedding.has_api_key
                      ? 'Leave blank to keep saved key'
                      : 'Optional for local endpoints'
                  }
                  disabled={embProvider === 'none'}
                  autoComplete="off"
                />
                {settings?.embedding.has_api_key && (
                  <button
                    type="button"
                    className="btn btn--secondary"
                    onClick={() => {
                      setEmbApiKey('');
                      setClearEmbKey((v) => !v);
                    }}
                  >
                    {clearEmbKey ? 'Keep key' : 'Clear key'}
                  </button>
                )}
              </div>
            </div>
          </fieldset>

          {error && (
            <p className="error-banner" role="alert">
              {error}
            </p>
          )}

          <div className="modal-actions">
            <button type="button" className="btn btn--secondary" onClick={onClose}>
              Cancel changes
            </button>
            <button type="submit" className="btn btn--primary" disabled={saving}>
              {saving ? 'Saving settings…' : 'Save settings'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
