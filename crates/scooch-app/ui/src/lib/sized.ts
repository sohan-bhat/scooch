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

const CRAMPED = '(max-width: 760px), (max-height: 540px)';

function watchCramped(changed: () => void) {
  const query = window.matchMedia(CRAMPED);
  query.addEventListener('change', changed);
  return () => query.removeEventListener('change', changed);
}

export function useCramped() {
  return useSyncExternalStore(watchCramped, () => window.matchMedia(CRAMPED).matches);
}
