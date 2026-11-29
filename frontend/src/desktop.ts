import { invoke, isTauri } from '@tauri-apps/api/core';

export function isDesktopApp(): boolean {
  return isTauri();
}

export async function getDesktopApiBase(): Promise<string> {
  if (!isTauri()) return '';
  return invoke<string>('get_api_base');
}

export async function pickNativeFolder(): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string | null>('pick_notes_folder');
}
