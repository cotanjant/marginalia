import {
  ChatProviderKind,
  EmbeddingProviderKind,
  PublicChatConfig,
  PublicEmbeddingConfig,
} from './api';

export type ChatPresetId = 'openai' | 'gemini' | 'anthropic' | 'ollama' | 'custom';
export type EmbeddingPresetId = 'none' | 'openai' | 'gemini' | 'ollama' | 'custom';

export interface ChatPreset {
  id: ChatPresetId;
  label: string;
  provider: ChatProviderKind;
  baseUrl: string;
  models: string[];
  needsKey: boolean;
  hint: string;
}

export interface EmbeddingPreset {
  id: EmbeddingPresetId;
  label: string;
  provider: EmbeddingProviderKind;
  baseUrl: string;
  models: string[];
  needsKey: boolean;
  hint: string;
}

export const CHAT_PRESETS: ChatPreset[] = [
  {
    id: 'openai',
    label: 'OpenAI (ChatGPT)',
    provider: 'openai_compatible',
    baseUrl: 'https://api.openai.com/v1',
    models: ['gpt-4o-mini', 'gpt-4o', 'gpt-4.1-mini'],
    needsKey: true,
    hint: 'Get an API key at platform.openai.com',
  },
  {
    id: 'gemini',
    label: 'Google Gemini',
    provider: 'openai_compatible',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai',
    models: ['gemini-2.5-flash', 'gemini-2.5-pro', 'gemini-2.0-flash'],
    needsKey: true,
    hint: 'Get an API key at aistudio.google.com',
  },
  {
    id: 'anthropic',
    label: 'Anthropic (Claude)',
    provider: 'anthropic',
    baseUrl: 'https://api.anthropic.com',
    models: ['claude-sonnet-4-5', 'claude-haiku-4-5'],
    needsKey: true,
    hint: 'Get an API key at console.anthropic.com',
  },
  {
    id: 'ollama',
    label: 'Ollama (Local & Private)',
    provider: 'openai_compatible',
    baseUrl: 'http://127.0.0.1:11434/v1',
    models: ['llama3.2', 'qwen2.5', 'mistral'],
    needsKey: false,
    hint: 'Runs privately on your computer — no API key needed',
  },
  {
    id: 'custom',
    label: 'Custom OpenAI-compatible',
    provider: 'openai_compatible',
    baseUrl: '',
    models: [],
    needsKey: true,
    hint: 'OpenRouter, Groq, DeepSeek, LM Studio, or any compatible endpoint',
  },
];

export const EMBEDDING_PRESETS: EmbeddingPreset[] = [
  {
    id: 'none',
    label: 'Built-in offline search (Recommended)',
    provider: 'none',
    baseUrl: 'https://api.openai.com/v1',
    models: ['text-embedding-3-small'],
    needsKey: false,
    hint: 'Fast local keyword search — works offline with no API key',
  },
  {
    id: 'openai',
    label: 'OpenAI Semantic Search',
    provider: 'openai_compatible',
    baseUrl: 'https://api.openai.com/v1',
    models: ['text-embedding-3-small', 'text-embedding-3-large'],
    needsKey: true,
    hint: 'Uses your OpenAI key for semantic similarity search',
  },
  {
    id: 'gemini',
    label: 'Google Gemini Semantic Search',
    provider: 'openai_compatible',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai',
    models: ['text-embedding-004'],
    needsKey: true,
    hint: 'Uses your Google AI Studio key for semantic search',
  },
  {
    id: 'ollama',
    label: 'Ollama Local Semantic Search',
    provider: 'openai_compatible',
    baseUrl: 'http://127.0.0.1:11434/v1',
    models: ['nomic-embed-text', 'mxbai-embed-large'],
    needsKey: false,
    hint: 'Local semantic embeddings via Ollama — no API key needed',
  },
  {
    id: 'custom',
    label: 'Custom OpenAI-compatible',
    provider: 'openai_compatible',
    baseUrl: '',
    models: [],
    needsKey: true,
    hint: 'Any custom OpenAI-compatible /embeddings endpoint',
  },
];

export function isLocalOllamaUrl(url?: string | null): boolean {
  if (!url) return false;
  return url.includes('11434');
}

export function detectChatPreset(cfg: PublicChatConfig): ChatPresetId {
  if (cfg.provider === 'anthropic') return 'anthropic';
  const url = cfg.base_url.toLowerCase();
  if (url.includes('api.openai.com')) return 'openai';
  if (url.includes('generativelanguage.googleapis.com')) return 'gemini';
  if (url.includes('11434')) return 'ollama';
  return 'custom';
}

export function detectEmbeddingPreset(cfg: PublicEmbeddingConfig): EmbeddingPresetId {
  if (cfg.provider === 'none') return 'none';
  const url = cfg.base_url.toLowerCase();
  if (url.includes('api.openai.com')) return 'openai';
  if (url.includes('generativelanguage.googleapis.com')) return 'gemini';
  if (url.includes('11434')) return 'ollama';
  return 'custom';
}
