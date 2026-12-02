import type { Problem, View } from '~/backend/types';
import { Button } from '~/components/ui/button';
import { copy, fill } from '~/lib/copy';

export type Act = { label: string; run: () => void; busy?: boolean };
export type Said = { line: string; fix: Act | null; shown: boolean };

export function problemLine(problem: Problem, act: (problem: Problem) => void, pick: () => void): Omit<Said, 'shown'> {
  const fix = (label: string) => ({ label, run: () => act(problem) });
  switch (problem.kind) {
    case 'automation':
      return { line: copy.problem.automation.line, fix: fix(copy.problem.automation.fix) };
    case 'asking':
      return { line: copy.problem.asking.line, fix: null };
    case 'finder':
      return { line: copy.problem.finder.line, fix: fix(copy.problem.finder.fix) };
    case 'move':
      return { line: copy.problem.move.line, fix: fix(copy.problem.move.fix) };
    case 'wallpaper':
      return { line: copy.problem.wallpaper[problem.what], fix: { label: copy.problem.wallpaper.fix, run: pick } };
    case 'gnome':
      return problem.icons === 'off' ? { line: copy.problem.gnome.line, fix: fix(copy.problem.gnome.fix) } : { line: copy.problem.gnome[problem.icons], fix: null };
    case 'unknown':
      return { line: fill(copy.problem.unknown.line, { desktop: problem.desktop }), fix: fix(fill(copy.problem.unknown.fix, { desktop: problem.desktop })) };
    case 'admin':
      return { line: copy.problem.admin.line, fix: fix(copy.problem.admin.fix) };
    case 'startup':
      return { line: copy.problem.startup.line, fix: fix(copy.problem.startup.fix) };
    case 'stopped':
      return { line: copy.problem.stopped.line, fix: fix(copy.problem.stopped.fix) };
    case 'screen':
      return { line: copy.problem.screen.line, fix: null };
    case 'other':
      return { line: copy.problem.other.line, fix: fix(copy.problem.other.fix) };
  }
}

function onLine(view: View) {
  const counted = view.counted;
  if (!counted) return copy.status.on.plain;
  if (counted.icons === 0) return copy.status.on.none;
  if (counted.icons === 1) return copy.status.on.one;
  if (counted.screens > 1) return fill(copy.status.on.spread, { n: counted.icons, screens: counted.screens });
  return fill(copy.status.on.many, { n: counted.icons });
}

export function said(view: View, act: (problem: Problem) => void, pick: () => void, flip: () => void): Said {
  const rest = (line: string): Said => ({ line, fix: null, shown: false });
  const failure = view.failure ? (copy.failure as Record<string, string>)[view.failure] ?? copy.failure.other : null;
  if (view.problem) {
    const problem = problemLine(view.problem, act, pick);
    return { line: failure ?? problem.line, fix: problem.fix, shown: true };
  }
  if (failure) return { line: failure, fix: null, shown: true };
  if (view.phase === 'starting') return rest(copy.status.starting);
  if (view.phase === 'stopping') return rest(copy.status.stopping);
  if (view.phase === 'off') {
    if (view.pending === 1) return rest(copy.status.pending.one);
    if (view.pending > 1) return rest(fill(copy.status.pending.many, { n: view.pending }));
    return rest(copy.status.off);
  }
  if (view.flipHelps && view.switches.flip === false) return { line: copy.hint.flip.line, fix: { label: copy.hint.flip.fix, run: flip }, shown: true };
  return rest(onLine(view));
}

const PLATE = 'flex min-h-[2.75rem] w-full flex-wrap items-center gap-x-[12px] gap-y-[8px] rounded-[10px] bg-room py-[8px] pr-[8px] pl-[12px] shadow-[0_0_0_1px_rgb(243_236_220/0.1),0_6px_20px_rgb(20_17_14/0.4)]';

export function Status({ line, fix, shown }: Said) {
  return (
    <div className={shown ? PLATE : 'sr-only'}>
      <p role="status" aria-live="polite" className="m-0 min-w-0 flex-1 basis-auto text-[0.8125rem] leading-[1.35] font-semibold text-paper">
        {line}
      </p>
      {fix && (
        <Button onClick={fix.run} className="ml-auto">
          {fix.label}
        </Button>
      )}
    </div>
  );
}
