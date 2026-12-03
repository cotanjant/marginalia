import React, { useEffect, useState } from 'react';
import {
  ChatProviderKind,
  EmbeddingProviderKind,
  PublicSettings,
  SettingsUpdate,
  TestConnectionResult,
  testConnection,
} from './api';
import {
  AppPlatform,
  getAppPlatform,
  getDefaultNotesDir,
  importMarkdownFiles,
  isDesktopApp,
  pickNativeFolder,
} from './desktop';
import {
  CHAT_PRESETS,
  ChatPresetId,
  EMBEDDING_PRESETS,
  EmbeddingPresetId,
  detectChatPreset,
  detectEmbeddingPreset,
} from './presets';

interface SettingsModalProps {
  open: boolean;
  settings: PublicSettings | null;
  onClose: () => void;
  onSave: (update: SettingsUpdate) => Promise<void>;
  onNotesImported?: () => Promise<void>;
}

const CUSTOM_MODEL_OPTION = '__custom__';

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  settings,
  onClose,
  onSave,
  onNotesImported,
}) => {
  const nativeApp = isDesktopApp();
  const [platform, setPlatform] = useState<AppPlatform>(nativeApp ? 'desktop' : 'web');
  const [notesDir, setNotesDir] = useState('');
  const [importing, setImporting] = useState(false);
  const [importNotice, setImportNotice] = useState<string | null>(null);

  const [chatPreset, setChatPreset] = useState<ChatPresetId>('openai');
  const [chatProvider, setChatProvider] = useState<ChatProviderKind>('openai_compatible');
  const [chatBaseUrl, setChatBaseUrl] = useState('https://api.openai.com/v1');
  const [chatModel, setChatModel] = useState('gpt-4o-mini');
  const [chatCustomModel, setChatCustomModel] = useState(false);
  const [chatApiKey, setChatApiKey] = useState('');
  const [clearChatKey, setClearChatKey] = useState(false);
  const [testingChat, setTestingChat] = useState(false);
  const [chatTestResult, setChatTestResult] = useState<TestConnectionResult | null>(null);

  const [embPreset, setEmbPreset] = useState<EmbeddingPresetId>('none');
  const [embProvider, setEmbProvider] = useState<EmbeddingProviderKind>('none');
  const [embBaseUrl, setEmbBaseUrl] = useState('https://api.openai.com/v1');
  const [embModel, setEmbModel] = useState('text-embedding-3-small');
  const [embCustomModel, setEmbCustomModel] = useState(false);
  const [embApiKey, setEmbApiKey] = useState('');
  const [clearEmbKey, setClearEmbKey] = useState(false);
  const [testingEmb, setTestingEmb] = useState(false);
  const [embTestResult, setEmbTestResult] = useState<TestConnectionResult | null>(null);

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    getAppPlatform().then(setPlatform).catch(() => {});
  }, []);

  useEffect(() => {
    if (!open || !settings) return;
    setNotesDir(settings.notes_dir ?? '');
    setImportNotice(null);

    const cId = detectChatPreset(settings.chat);
    const cPreset = CHAT_PRESETS.find((p) => p.id === cId)!;
    setChatPreset(cId);
    setChatProvider(settings.chat.provider);
    setChatBaseUrl(settings.chat.base_url);
    setChatModel(settings.chat.model);
    setChatCustomModel(!cPreset.models.includes(settings.chat.model));
    setChatApiKey('');
    setClearChatKey(false);
    setChatTestResult(null);

    const eId = detectEmbeddingPreset(settings.embedding);
    const ePreset = EMBEDDING_PRESETS.find((p) => p.id === eId)!;
    setEmbPreset(eId);
    setEmbProvider(settings.embedding.provider);
    setEmbBaseUrl(settings.embedding.base_url);
    setEmbModel(settings.embedding.model);
    setEmbCustomModel(!ePreset.models.includes(settings.embedding.model));
    setEmbApiKey('');
    setClearEmbKey(false);
    setEmbTestResult(null);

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

  const isMobileNative = platform === 'android' || platform === 'ios';
  const activeChatPreset = CHAT_PRESETS.find((p) => p.id === chatPreset)!;
  const activeEmbPreset = EMBEDDING_PRESETS.find((p) => p.id === embPreset)!;

  const buildChatPayload = () => ({
    provider: chatProvider,
    base_url: chatBaseUrl.trim(),
    model: chatModel.trim(),
    ...(clearChatKey
      ? { clear_api_key: true }
      : chatApiKey.trim()
        ? { api_key: chatApiKey.trim() }
        : {}),
  });

  const buildEmbPayload = () => ({
    provider: embProvider,
    base_url: embBaseUrl.trim(),
    model: embModel.trim(),
    ...(clearEmbKey
      ? { clear_api_key: true }
      : embApiKey.trim()
        ? { api_key: embApiKey.trim() }
        : {}),
  });

  const handleBrowseFolder = async () => {
    const picked = await pickNativeFolder();
    if (picked) setNotesDir(picked);
  };

  const handleUseDefaultFolder = async () => {
    const dir = await getDefaultNotesDir();
    if (dir) setNotesDir(dir);
  };

  const handleImportFiles = async () => {
    setImporting(true);
    setImportNotice(null);
    setError(null);
    try {
      const res = await importMarkdownFiles();
      if (!res) return;
      if (res.imported.length > 0) {
        setImportNotice(
          `Imported ${res.imported.length} markdown note${res.imported.length === 1 ? '' : 's'}.`,
        );
        if (onNotesImported) await onNotesImported();
      } else if (res.skipped > 0) {
        setImportNotice('No readable Markdown files were imported.');
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to import notes');
    } finally {
      setImporting(false);
    }
  };

  const handleTestChat = async () => {
    setTestingChat(true);
    setChatTestResult(null);
    try {
      const res = await testConnection({ target: 'chat', chat: buildChatPayload() });
      setChatTestResult(res);
    } catch (err) {
      setChatTestResult({
        ok: false,
        message: err instanceof Error ? err.message : 'Connection test failed',
      });
    } finally {
      setTestingChat(false);
    }
  };

  const handleTestEmbedding = async () => {
    setTestingEmb(true);
    setEmbTestResult(null);
    try {
      const res = await testConnection({ target: 'embedding', embedding: buildEmbPayload() });
      setEmbTestResult(res);
    } catch (err) {
      setEmbTestResult({
        ok: false,
        message: err instanceof Error ? err.message : 'Connection test failed',
      });
    } finally {
      setTestingEmb(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onSave({
        notes_dir: notesDir.trim(),
        chat: buildChatPayload(),
        embedding: buildEmbPayload(),
      });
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
          <h2 id="settings-title">Workspace and AI settings</h2>
          <button type="button" className="btn btn--secondary" onClick={onClose}>
            Close dialog
          </button>
        </div>

        <form onSubmit={handleSubmit} className="settings-form">
          <p className="muted-note">
            Your notes stay in plain Markdown files on your device. API keys are saved only in your
            local settings file and never shared.
          </p>

          <fieldset className="settings-group">
            <legend>1. Notes folder</legend>
            <div className="field">
              <label htmlFor="notes-dir-input">Folder containing your .md notes</label>
              <div className="input-action-row">
                <input
                  id="notes-dir-input"
                  type="text"
                  value={notesDir}
                  onChange={(e) => setNotesDir(e.target.value)}
                  placeholder={isMobileNative ? 'App local notes folder' : '/home/user/notes'}
                  autoComplete="off"
                />
                {nativeApp && !isMobileNative && (
                  <button
                    type="button"
                    className="btn btn--secondary"
                    onClick={() => void handleBrowseFolder()}
                  >
                    Browse folder…
                  </button>
                )}
                {isMobileNative && (
                  <button
                    type="button"
                    className="btn btn--secondary"
                    onClick={() => void handleUseDefaultFolder()}
                  >
                    Use app folder
                  </button>
                )}
              </div>
              {isMobileNative && (
                <div className="test-row">
                  <button
                    type="button"
                    className="btn btn--secondary btn--compact"
                    onClick={() => void handleImportFiles()}
                    disabled={importing}
                  >
                    {importing ? 'Importing…' : 'Import .md files…'}
                  </button>
                  {importNotice && (
                    <span className="test-ok" role="status">
                      {importNotice}
                    </span>
                  )}
                </div>
              )}
              {isMobileNative && (
                <span className="field-hint">
                  Android keeps your notes as plain .md files inside the app folder. Use Import to
                  copy existing Markdown files from device storage.
                </span>
              )}
            </div>
          </fieldset>

          <fieldset className="settings-group">
            <legend>2. AI Assistant (Chat)</legend>
            <div className="field-row">
              <div className="field">
                <label htmlFor="chat-preset-select">AI service</label>
                <select
                  id="chat-preset-select"
                  value={chatPreset}
                  onChange={(e) => {
                    const id = e.target.value as ChatPresetId;
                    const preset = CHAT_PRESETS.find((p) => p.id === id)!;
                    setChatPreset(id);
                    setChatProvider(preset.provider);
                    if (preset.baseUrl) setChatBaseUrl(preset.baseUrl);
                    if (preset.models.length > 0) {
                      setChatModel(preset.models[0]);
                      setChatCustomModel(false);
                    } else {
                      setChatCustomModel(true);
                    }
                    setChatTestResult(null);
                  }}
                >
                  {CHAT_PRESETS.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.label}
                    </option>
                  ))}
                </select>
              </div>

              <div className="field">
                <label htmlFor="chat-model-select">Model</label>
                {activeChatPreset.models.length > 0 ? (
                  <select
                    id="chat-model-select"
                    value={chatCustomModel ? CUSTOM_MODEL_OPTION : chatModel}
                    onChange={(e) => {
                      if (e.target.value === CUSTOM_MODEL_OPTION) {
                        setChatCustomModel(true);
                      } else {
                        setChatCustomModel(false);
                        setChatModel(e.target.value);
                      }
                      setChatTestResult(null);
                    }}
                  >
                    {activeChatPreset.models.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                    <option value={CUSTOM_MODEL_OPTION}>Custom model name…</option>
                  </select>
                ) : (
                  <input
                    id="chat-model-select"
                    type="text"
                    value={chatModel}
                    onChange={(e) => setChatModel(e.target.value)}
                    placeholder="e.g. deepseek-chat"
                  />
                )}
              </div>
            </div>

            {chatCustomModel && activeChatPreset.models.length > 0 && (
              <div className="field">
                <label htmlFor="chat-custom-model">Custom model name</label>
                <input
                  id="chat-custom-model"
                  type="text"
                  value={chatModel}
                  onChange={(e) => setChatModel(e.target.value)}
                  placeholder="Enter exact model ID"
                />
              </div>
            )}

            <div className="field">
              <div className="label-row">
                <label htmlFor="chat-api-key">
                  {activeChatPreset.needsKey ? 'API key' : 'API key (optional for Ollama)'}
                </label>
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
                    setChatTestResult(null);
                  }}
                  placeholder={
                    settings?.chat.has_api_key
                      ? 'Leave blank to keep saved key'
                      : activeChatPreset.needsKey
                        ? 'Paste your API key'
                        : 'Not needed for local Ollama'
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
              <span className="field-hint">{activeChatPreset.hint}</span>
            </div>

            <details className="advanced-details" open={chatPreset === 'custom'}>
              <summary>Advanced endpoint URL</summary>
              <div className="field">
                <label htmlFor="chat-base-url">Base URL</label>
                <input
                  id="chat-base-url"
                  type="url"
                  value={chatBaseUrl}
                  onChange={(e) => setChatBaseUrl(e.target.value)}
                  placeholder="https://api.openai.com/v1"
                />
              </div>
            </details>

            <div className="test-row">
              <button
                type="button"
                className="btn btn--secondary btn--compact"
                onClick={() => void handleTestChat()}
                disabled={testingChat}
              >
                {testingChat ? 'Testing connection…' : 'Test connection'}
              </button>
              {chatTestResult && (
                <span
                  className={chatTestResult.ok ? 'test-ok' : 'test-err'}
                  role="status"
                >
                  {chatTestResult.message}
                </span>
              )}
            </div>
          </fieldset>

          <fieldset className="settings-group">
            <legend>3. Search &amp; Embeddings (Optional)</legend>
            <div className="field">
              <label htmlFor="emb-preset-select">Search mode</label>
              <select
                id="emb-preset-select"
                value={embPreset}
                onChange={(e) => {
                  const id = e.target.value as EmbeddingPresetId;
                  const preset = EMBEDDING_PRESETS.find((p) => p.id === id)!;
                  setEmbPreset(id);
                  setEmbProvider(preset.provider);
                  if (preset.baseUrl) setEmbBaseUrl(preset.baseUrl);
                  if (preset.models.length > 0) {
                    setEmbModel(preset.models[0]);
                    setEmbCustomModel(false);
                  } else {
                    setEmbCustomModel(true);
                  }
                  setEmbTestResult(null);
                }}
              >
                {EMBEDDING_PRESETS.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>
              <span className="field-hint">{activeEmbPreset.hint}</span>
            </div>

            {embProvider !== 'none' && (
              <>
                <div className="field-row">
                  <div className="field">
                    <label htmlFor="emb-model-select">Embedding model</label>
                    {activeEmbPreset.models.length > 0 ? (
                      <select
                        id="emb-model-select"
                        value={embCustomModel ? CUSTOM_MODEL_OPTION : embModel}
                        onChange={(e) => {
                          if (e.target.value === CUSTOM_MODEL_OPTION) {
                            setEmbCustomModel(true);
                          } else {
                            setEmbCustomModel(false);
                            setEmbModel(e.target.value);
                          }
                          setEmbTestResult(null);
                        }}
                      >
                        {activeEmbPreset.models.map((m) => (
                          <option key={m} value={m}>
                            {m}
                          </option>
                        ))}
                        <option value={CUSTOM_MODEL_OPTION}>Custom model name…</option>
                      </select>
                    ) : (
                      <input
                        id="emb-model-select"
                        type="text"
                        value={embModel}
                        onChange={(e) => setEmbModel(e.target.value)}
                      />
                    )}
                  </div>

                  <div className="field">
                    <div className="label-row">
                      <label htmlFor="emb-api-key">
                        {activeEmbPreset.needsKey ? 'Embedding API key' : 'API key (optional)'}
                      </label>
                      {settings?.embedding.has_api_key && !clearEmbKey && (
                        <span className="status-pill">Saved</span>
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
                          setEmbTestResult(null);
                        }}
                        placeholder={
                          settings?.embedding.has_api_key
                            ? 'Keep saved key'
                            : activeEmbPreset.needsKey
                              ? 'Paste key'
                              : 'Optional'
                        }
                        autoComplete="off"
                      />
                      {settings?.embedding.has_api_key && (
                        <button
                          type="button"
                          className="btn btn--secondary btn--compact"
                          onClick={() => {
                            setEmbApiKey('');
                            setClearEmbKey((v) => !v);
                          }}
                        >
                          {clearEmbKey ? 'Keep' : 'Clear'}
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                {embCustomModel && activeEmbPreset.models.length > 0 && (
                  <div className="field">
                    <label htmlFor="emb-custom-model">Custom embedding model</label>
                    <input
                      id="emb-custom-model"
                      type="text"
                      value={embModel}
                      onChange={(e) => setEmbModel(e.target.value)}
                    />
                  </div>
                )}

                <details className="advanced-details" open={embPreset === 'custom'}>
                  <summary>Advanced embedding endpoint URL</summary>
                  <div className="field">
                    <label htmlFor="emb-base-url">Base URL</label>
                    <input
                      id="emb-base-url"
                      type="url"
                      value={embBaseUrl}
                      onChange={(e) => setEmbBaseUrl(e.target.value)}
                    />
                  </div>
                </details>

                <div className="test-row">
                  <button
                    type="button"
                    className="btn btn--secondary btn--compact"
                    onClick={() => void handleTestEmbedding()}
                    disabled={testingEmb}
                  >
                    {testingEmb ? 'Testing…' : 'Test embedding connection'}
                  </button>
                  {embTestResult && (
                    <span
                      className={embTestResult.ok ? 'test-ok' : 'test-err'}
                      role="status"
                    >
                      {embTestResult.message}
                    </span>
                  )}
                </div>
              </>
            )}
          </fieldset>

          {error && (
            <p className="error-banner" role="alert">
              {error}
            </p>
          )}

          <div className="modal-actions">
            <button type="button" className="btn btn--secondary" onClick={onClose}>
              Cancel
            </button>
            <button type="submit" className="btn btn--primary" disabled={saving}>
              {saving ? 'Saving…' : 'Save settings'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
