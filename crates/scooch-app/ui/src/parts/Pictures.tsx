import { Plus } from '@phosphor-icons/react';
import { type WheelEvent, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { Picture } from '~/backend/types';
import { Button } from '~/components/ui/button';
import { ToggleGroup, ToggleGroupItem } from '~/components/ui/toggle-group';
import { copy } from '~/lib/copy';
import { sized, useRatio } from '~/lib/sized';
import { useSize } from '~/lib/useSize';

const WIDTH = 70;
const HEIGHT = 44;
const STEP = 8;
const AHEAD = 160;

const nameOf = (path: string) => path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, '').replace(/[-_]+/g, ' ') ?? path;

export function Pictures({ pictures, current, onUse, onPick }: { pictures: Picture[]; current: string | null; onUse: (path: string) => void; onPick: () => void }) {
  const ratio = useRatio();
  const [strip, size] = useSize<HTMLDivElement>();
  const row = useRef<HTMLDivElement>(null);
  const [asked, setAsked] = useState(STEP);
  const [loaded, setLoaded] = useState<Record<string, boolean>>({});
  const revealed = useRef(new Set<string>());
  const tried = pictures.slice(0, asked);
  const waiting = tried.findIndex((picture) => loaded[picture.path] === undefined);
  const more = waiting < 0 && asked < pictures.length;
  const shows = (path: string, index: number) => {
    if (loaded[path] && (waiting < 0 || index < waiting)) revealed.current.add(path);
    return loaded[path] === true && revealed.current.has(path);
  };

  const reach = useCallback(() => {
    const view = strip.current;
    const content = row.current;
    if (view && content && content.offsetWidth - view.scrollLeft - view.clientWidth < AHEAD) setAsked((now) => now + STEP);
  }, [strip]);

  useLayoutEffect(() => {
    if (more) reach();
  }, [more, reach, asked, size.width]);
  useEffect(() => {
    setLoaded((now) => (Object.values(now).includes(false) ? Object.fromEntries(Object.entries(now).filter(([, ok]) => ok)) : now));
  }, [pictures]);

  const wheel = (event: WheelEvent<HTMLDivElement>) => {
    if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) event.currentTarget.scrollLeft += event.deltaY;
  };
  const settle = (path: string, ok: boolean) => setLoaded((now) => (now[path] === ok ? now : { ...now, [path]: ok }));

  return (
    <div ref={strip} onScroll={more ? reach : undefined} onWheel={wheel} className="strip w-full shrink-0 overflow-x-scroll overflow-y-hidden">
      <div ref={row} className="flex w-max items-center gap-[8px] px-[16px] pt-[8px] pb-[6px]">
        <Button variant="quiet" onClick={onPick} aria-label={copy.pictures.pick} className="rounded-[8px] px-0 text-[1rem]" style={{ width: HEIGHT, height: HEIGHT }}>
          <Plus weight="bold" aria-hidden />
        </Button>
        <ToggleGroup type="single" value={current ?? ''} onValueChange={(path) => path && onUse(path)} aria-label={copy.pictures.label}>
          {tried.map((picture, index) =>
            loaded[picture.path] === false ? null : (
              <ToggleGroupItem key={picture.path} value={picture.path} aria-label={nameOf(picture.path)} hidden={!shows(picture.path, index)} className="animate-tile" style={{ width: WIDTH, height: HEIGHT }}>
                <img
                  src={sized(picture.thumb, WIDTH * ratio, HEIGHT * ratio)}
                  alt=""
                  draggable={false}
                  decoding="async"
                  onLoad={() => settle(picture.path, true)}
                  onError={() => settle(picture.path, false)}
                  className="size-full object-cover"
                />
              </ToggleGroupItem>
            )
          )}
        </ToggleGroup>
      </div>
    </div>
  );
}
