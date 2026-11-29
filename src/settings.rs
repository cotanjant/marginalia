use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Supported chat completion providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatProviderKind {
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
    Anthropic,
}

/// Supported embedding providers (configured independently from chat).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingProviderKind {
    None,
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
}

/// Backend-only configuration for the chat LLM provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatProviderConfig {
    pub provider: ChatProviderKind,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

impl Default for ChatProviderConfig {
    fn default() -> Self {
        Self {
            provider: ChatProviderKind::OpenAiCompatible,
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
            api_key: None,
        }
    }
}

/// Backend-only configuration for the embedding provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbeddingProviderConfig {
    pub provider: EmbeddingProviderKind,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

impl Default for EmbeddingProviderConfig {
    fn default() -> Self {
        Self {
            provider: EmbeddingProviderKind::None,
            base_url: "https://api.openai.com/v1".to_string(),
            model: "text-embedding-3-small".to_string(),
            api_key: None,
        }
    }
}

/// Full local application settings stored on disk in `<data_dir>/config.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub notes_dir: Option<String>,
    #[serde(default)]
    pub chat: ChatProviderConfig,
    #[serde(default)]
    pub embedding: EmbeddingProviderConfig,
}

/// Public view of chat provider settings sent to the browser (never exposes `api_key`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicChatConfig {
    pub provider: ChatProviderKind,
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
}

/// Public view of embedding provider settings sent to the browser (never exposes `api_key`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicEmbeddingConfig {
    pub provider: EmbeddingProviderKind,
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
}

/// Public settings response sent to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicSettings {
    pub notes_dir: Option<String>,
    pub chat: PublicChatConfig,
    pub embedding: PublicEmbeddingConfig,
}

impl Settings {
    /// Convert full settings into a browser-safe representation without secret keys.
    pub fn to_public(&self) -> PublicSettings {
        PublicSettings {
            notes_dir: self.notes_dir.clone(),
            chat: PublicChatConfig {
                provider: self.chat.provider,
                base_url: self.chat.base_url.clone(),
                model: self.chat.model.clone(),
                has_api_key: self
                    .chat
                    .api_key
                    .as_ref()
                    .is_some_and(|k| !k.trim().is_empty()),
            },
            embedding: PublicEmbeddingConfig {
                provider: self.embedding.provider,
                base_url: self.embedding.base_url.clone(),
                model: self.embedding.model.clone(),
                has_api_key: self
                    .embedding
                    .api_key
                    .as_ref()
                    .is_some_and(|k| !k.trim().is_empty()),
            },
        }
    }
}

/// Partial update payload for a provider configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct ProviderUpdate<K> {
    pub provider: Option<K>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

impl<K> Default for ProviderUpdate<K> {
    fn default() -> Self {
        Self {
            provider: None,
            base_url: None,
            model: None,
            api_key: None,
            clear_api_key: false,
        }
    }
}

/// Request payload for `PUT /api/settings`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsUpdate {
    #[serde(default)]
    pub notes_dir: Option<String>,
    #[serde(default)]
    pub chat: Option<ProviderUpdate<ChatProviderKind>>,
    #[serde(default)]
    pub embedding: Option<ProviderUpdate<EmbeddingProviderKind>>,
}

/// Apply an `api_key` update: `None` keeps existing key, `Some("")` or `clear` wipes it.
fn apply_api_key_update(existing: &mut Option<String>, incoming: Option<String>, clear: bool) {
    if clear {
        *existing = None;
        return;
    }
    if let Some(raw) = incoming {
        let trimmed = raw.trim().to_string();
        *existing = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }
}

impl Settings {
    /// Apply a partial `SettingsUpdate` after `notes_dir` has already been validated.
    pub fn apply_update(&mut self, update: SettingsUpdate) {
        if let Some(dir) = update.notes_dir {
            let trimmed = dir.trim().to_string();
            self.notes_dir = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        if let Some(chat) = update.chat {
            if let Some(p) = chat.provider {
                self.chat.provider = p;
            }
            if let Some(url) = chat.base_url {
                self.chat.base_url = url.trim().trim_end_matches('/').to_string();
            }
            if let Some(model) = chat.model {
                self.chat.model = model.trim().to_string();
            }
            apply_api_key_update(&mut self.chat.api_key, chat.api_key, chat.clear_api_key);
        }
        if let Some(emb) = update.embedding {
            if let Some(p) = emb.provider {
                self.embedding.provider = p;
            }
            if let Some(url) = emb.base_url {
                self.embedding.base_url = url.trim().trim_end_matches('/').to_string();
            }
            if let Some(model) = emb.model {
                self.embedding.model = model.trim().to_string();
            }
            apply_api_key_update(
                &mut self.embedding.api_key,
                emb.api_key,
                emb.clear_api_key,
            );
        }
    }
}

/// Persists settings atomically to `<data_dir>/config.json` with restrictive permissions.
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// Create a store backed by `<data_dir>/config.json`.
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            path: data_dir.as_ref().join("config.json"),
        }
    }

    /// Return the path of the backing config file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load settings from disk, returning defaults if the file does not exist yet.
    pub fn load(&self) -> Result<Settings> {
        if !self.path.exists() {
            return Ok(Settings::default());
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("failed to read settings at {}", self.path.display()))?;
        let settings = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse settings at {}", self.path.display()))?;
        Ok(settings)
    }

    /// Save settings atomically via a temporary file with `0600` mode on Unix.
    pub fn save(&self, settings: &Settings) -> Result<()> {
        let parent = self
            .path
            .parent()
            .context("settings path has no parent directory")?;
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create data dir {}", parent.display()))?;

        let tmp_path = parent.join(format!(".config.json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(settings)?;
        std::fs::write(&tmp_path, bytes)
            .with_context(|| format!("failed to write temp settings {}", tmp_path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&tmp_path, perms)?;
        }

        std::fs::rename(&tmp_path, &self.path)
            .with_context(|| format!("failed to rename settings to {}", self.path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "marginalia-settings-{}-{}",
            name,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_roundtrip_and_public_hides_keys() {
        let dir = temp_dir("roundtrip");
        let store = SettingsStore::new(&dir);
        let mut settings = Settings::default();
        settings.apply_update(SettingsUpdate {
            notes_dir: Some(dir.to_string_lossy().to_string()),
            chat: Some(ProviderUpdate {
                provider: Some(ChatProviderKind::Anthropic),
                base_url: Some("https://api.anthropic.com/".to_string()),
                model: Some("claude-sonnet-4-5".to_string()),
                api_key: Some("sk-secret-chat-123".to_string()),
                clear_api_key: false,
            }),
            embedding: Some(ProviderUpdate {
                provider: Some(EmbeddingProviderKind::OpenAiCompatible),
                base_url: Some("https://api.openai.com/v1".to_string()),
                model: Some("text-embedding-3-small".to_string()),
                api_key: Some("sk-secret-embed-456".to_string()),
                clear_api_key: false,
            }),
        });

        store.save(&settings).unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.chat.provider, ChatProviderKind::Anthropic);
        assert_eq!(reloaded.chat.api_key.as_deref(), Some("sk-secret-chat-123"));
        assert_eq!(
            reloaded.embedding.provider,
            EmbeddingProviderKind::OpenAiCompatible
        );
        assert_eq!(
            reloaded.embedding.api_key.as_deref(),
            Some("sk-secret-embed-456")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let public_json = serde_json::to_string(&reloaded.to_public()).unwrap();
        assert!(!public_json.contains("sk-secret-chat-123"));
        assert!(!public_json.contains("sk-secret-embed-456"));
        assert!(reloaded.to_public().chat.has_api_key);
        assert!(reloaded.to_public().embedding.has_api_key);

        // Partial update with api_key omitted keeps saved keys.
        let mut updated = reloaded;
        updated.apply_update(SettingsUpdate {
            notes_dir: None,
            chat: Some(ProviderUpdate {
                model: Some("claude-haiku-4-5".to_string()),
                ..Default::default()
            }),
            embedding: Some(ProviderUpdate {
                clear_api_key: true,
                ..Default::default()
            }),
        });
        assert_eq!(updated.chat.api_key.as_deref(), Some("sk-secret-chat-123"));
        assert_eq!(updated.embedding.api_key, None);
        assert!(!updated.to_public().embedding.has_api_key);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
