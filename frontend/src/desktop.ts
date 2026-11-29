interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

function getTauriInternals(): TauriInternals | null {
  if (typeof window === 'undefined') return null;
  const internals = (window as unknown as { __TAURI_INTERNALS__?: TauriInternals })
    .__TAURI_INTERNALS__;
  return internals && typeof internals.invoke === 'function' ? internals : null;
}

export function isDesktopApp(): boolean {
  return getTauriInternals() !== null;
}

export async function getDesktopApiBase(): Promise<string> {
  const tauri = getTauriInternals();
  if (!tauri) return '';
  return tauri.invoke<string>('get_api_base');
}

export async function pickNativeFolder(): Promise<string | null> {
  const tauri = getTauriInternals();
  if (!tauri) return null;
  return tauri.invoke<string | null>('pick_notes_folder');
}
