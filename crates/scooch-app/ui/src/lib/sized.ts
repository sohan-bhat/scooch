import { useSyncExternalStore } from 'react';

export function sized(src: string, width: number, height: number) {
  const w = Math.max(1, Math.round(width));
  const h = Math.max(1, Math.round(height));
  return `${src}${src.includes('?') ? '&' : '?'}w=${w}&h=${h}`;
}

function watchRatio(changed: () => void) {
  const query = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
  query.addEventListener('change', changed);
  return () => query.removeEventListener('change', changed);
}

export function useRatio() {
  return useSyncExternalStore(watchRatio, () => window.devicePixelRatio);
}
