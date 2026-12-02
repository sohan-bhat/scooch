export type Command = 'turn-on' | 'turn-off' | 'fix' | 'other';

export type Choice<A> = { toggle: A | null; fix: A | null };

export function choose<A>(failed: Command | null, fix: A | null, toggle: A | null, again: (command: 'turn-on' | 'turn-off') => A | null): Choice<A> {
  if (!failed) return { toggle, fix };
  if (failed === 'turn-on' || failed === 'turn-off') {
    const retry = again(failed);
    if (retry) return { toggle: retry, fix: null };
  }
  if (failed === 'other') return toggle ? { toggle, fix: null } : { toggle: null, fix };
  return fix ? { toggle: null, fix } : { toggle, fix: null };
}
