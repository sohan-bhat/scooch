import { FilmStrip, type Icon, Image, ImageBroken, PaintBucket, Slideshow } from '@phosphor-icons/react';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Backend } from '~/backend';
import type { Picture, Problem, SwitchName, Switches as Values, View, WallpaperKind } from '~/backend/types';
import { copy } from '~/lib/copy';
import { Desk } from '~/parts/Desk';
import { Pictures } from '~/parts/Pictures';
import { type Act, Status, said } from '~/parts/Status';
import { Switches } from '~/parts/Switches';
import { choose } from '~/parts/choice';

const BLOCKING: Problem['kind'][] = ['unknown', 'move'];

const EMPTY: Record<WallpaperKind, Icon> = { slideshow: Slideshow, video: FilmStrip, moving: FilmStrip, color: PaintBucket, unreadable: ImageBroken, made: Image, other: Image };

type Held = { switches: Values; current?: string };

function useView(backend: Backend, first: View | null, later: Promise<View | null>) {
  const [base, setBase] = useState<View | null>(first);
  const [held, setHeld] = useState<Held>({ switches: {} });
  const loop = useRef({ running: false, dirty: false, waiting: [] as (() => void)[] });

  const refresh = useCallback(
    (after?: () => void) => {
      const state = loop.current;
      if (after) state.waiting.push(after);
      state.dirty = true;
      if (state.running) return;
      state.running = true;
      (async () => {
        while (state.dirty) {
          state.dirty = false;
          const answered = state.waiting.splice(0);
          try {
            const next = await backend.view();
            if (state.dirty) {
              state.waiting.unshift(...answered);
              continue;
            }
            setBase(next);
          } catch {
            if (state.dirty) {
              state.waiting.unshift(...answered);
              continue;
            }
          }
          for (const done of answered) done();
        }
        state.running = false;
      })();
    },
    [backend]
  );

  const set = useCallback(
    (name: SwitchName, on: boolean) => {
      setHeld((now) => ({ ...now, switches: { ...now.switches, [name]: on } }));
      backend.set(name, on).finally(() =>
        refresh(() =>
          setHeld((now) => {
            if (now.switches[name] !== on) return now;
            const switches = { ...now.switches };
            delete switches[name];
            return { ...now, switches };
          })
        )
      );
    },
    [backend, refresh]
  );

  const use = useCallback(
    (path: string) => {
      setHeld((now) => ({ ...now, current: path }));
      backend.use(path).finally(() => refresh(() => setHeld((now) => (now.current === path ? { switches: now.switches } : now))));
    },
    [backend, refresh]
  );

  useEffect(() => {
    let live = true;
    later.then((seen) => {
      if (live && seen) setBase((now) => now ?? seen);
    });
    return () => {
      live = false;
    };
  }, [later]);

  const view = useMemo(() => (base ? { ...base, switches: { ...base.switches, ...held.switches }, current: held.current ?? base.current } : null), [base, held]);
  return { view, known: base?.current ?? null, refresh, set, use };
}

function Header({ system, children }: { system?: View['system']; children?: ReactNode }) {
  return (
    <header data-tauri-drag-region className={`flex min-h-[64px] flex-wrap items-center justify-between gap-x-[24px] gap-y-[8px] px-[24px] py-[10px] cramped:min-h-[56px] cramped:px-[16px] cramped:py-[8px] ${system === 'macos' ? 'pl-[96px] cramped:pl-[88px]' : ''}`}>
      <h1 data-tauri-drag-region className="wordmark m-0 text-[1.625rem] text-paper cramped:text-[1.375rem]">
        {copy.name}
      </h1>
      {children}
    </header>
  );
}

export function App({ backend, first, later }: { backend: Backend; first: View | null; later: Promise<View | null> }) {
  const { view, known, refresh, set, use } = useView(backend, first, later);
  const [pictures, setPictures] = useState<Picture[]>([]);
  const [dropping, setDropping] = useState(false);

  useEffect(() => backend.subscribe(() => refresh()), [backend, refresh]);
  useEffect(() => {
    backend.pictures().then(setPictures, () => undefined);
  }, [backend, known]);
  useEffect(() => {
    const onFocus = () => refresh();
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [refresh]);
  useEffect(
    () =>
      backend.onDrop((hovering, path) => {
        setDropping(hovering);
        if (path) use(path);
      }),
    [backend, use]
  );
  useEffect(() => {
    if (view) document.documentElement.style.setProperty('--text-scale', String(view.textScale));
  }, [view?.textScale]);
  useEffect(() => {
    document.documentElement.toggleAttribute('data-calm', view?.reduceMotion ?? false);
  }, [view?.reduceMotion]);
  useEffect(() => {
    backend.firstOpen().then((first) => {
      if (first) backend.turnOn();
    });
  }, [backend]);

  const pick = useCallback(async () => {
    const path = await backend.pick();
    if (path) use(path);
  }, [backend, use]);

  if (!view) {
    return (
      <main className="grid h-full grid-rows-[auto_minmax(0,1fr)] bg-room">
        <Header />
      </main>
    );
  }

  const blocked = view.problem !== null && BLOCKING.includes(view.problem.kind);
  const words = said(
    view,
    (problem) => backend.fix(problem),
    pick,
    () => set('flip', true)
  );
  const on = view.phase === 'on' || view.phase === 'starting';
  const busy = view.phase === 'starting' || view.phase === 'stopping';
  const label = view.phase === 'starting' ? copy.pill.starting : view.phase === 'stopping' ? copy.pill.stopping : on ? copy.pill.off : copy.pill.on;
  const cannotTurnOn = view.problem?.kind === 'admin' && !on;
  const toggle: Act | null = blocked || cannotTurnOn ? null : { label, busy, run: () => (on ? backend.turnOff() : backend.turnOn()) };
  const again = (command: 'turn-on' | 'turn-off'): Act | null => {
    if (command === 'turn-on' && cannotTurnOn) return null;
    const named = view.phase === 'starting' ? copy.pill.starting : view.phase === 'stopping' ? copy.pill.stopping : command === 'turn-off' ? copy.pill.off : copy.pill.on;
    return { label: named, busy, run: () => (command === 'turn-off' ? backend.turnOff() : backend.turnOn()) };
  };
  const { pill, quiet } = choose<Act>(view.failedWith, words.fix, toggle, again);

  return (
    <>
      <main className="grid h-full grid-cols-[minmax(0,1fr)] grid-rows-[auto_minmax(0,1fr)_auto_minmax(0,auto)] bg-room" data-system={view.system}>
        <Header system={view.system}>{!blocked && <Switches values={view.switches} onChange={set} />}</Header>
        <div className="min-h-0 px-[40px] py-[12px] cramped:px-[24px] cramped:py-[8px]">
          <Desk monitors={view.monitors} system={view.system} empty={view.problem?.kind === 'wallpaper' ? EMPTY[view.problem.what] : undefined} />
        </div>
        <Status line={words.line} pill={pill} quiet={quiet} />
        {!blocked && <Pictures pictures={pictures} current={view.current} onUse={use} onPick={pick} />}
      </main>
      {dropping && (
        <div className="fixed inset-0 z-10 grid place-items-center bg-room/90 p-4">
          <div className="grid size-full place-items-center rounded-panel border-2 border-dashed border-paper/35">
            <p className="m-0 text-[2rem] font-semibold tracking-[-0.02em] text-paper">{copy.pictures.drop}</p>
          </div>
        </div>
      )}
    </>
  );
}
