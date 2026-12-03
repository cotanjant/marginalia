import { invoke, isTauri } from '@tauri-apps/api/core';

export type AppPlatform = 'desktop' | 'android' | 'ios' | 'web';

export interface ImportNotesResult {
  imported: string[];
  skipped: number;
}

let platformPromise: Promise<AppPlatform> | null = null;

export function isDesktopApp(): boolean {
  return isTauri();
}

export async function getAppPlatform(): Promise<AppPlatform> {
  if (!isTauri()) return 'web';
  if (!platformPromise) {
    platformPromise = invoke<string>('get_platform')
      .then((p): AppPlatform => {
        if (p === 'android' || p === 'ios' || p === 'desktop') return p;
        return 'desktop';
      })
      .catch((): AppPlatform => 'desktop');
  }
  return platformPromise;
}

export async function getDesktopApiBase(): Promise<string> {
  if (!isTauri()) return '';
  return invoke<string>('get_api_base');
}

export async function getDefaultNotesDir(): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string>('get_default_notes_dir').catch(() => null);
}

export async function pickNativeFolder(): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string | null>('pick_notes_folder');
}

export async function importMarkdownFiles(): Promise<ImportNotesResult | null> {
  if (!isTauri()) return null;
  return invoke<ImportNotesResult>('import_markdown_files');
}
