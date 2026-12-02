import type { Icon } from '@phosphor-icons/react';
import { type ReactNode, useEffect, useState } from 'react';
import type { Monitor, Rect, System } from '~/backend/types';
import { copy } from '~/lib/copy';
import { sized, useRatio } from '~/lib/sized';
import { useSize } from '~/lib/useSize';

const BARS: Record<System, { edge: 'top' | 'bottom'; points: number; everywhere: boolean }> = {
  macos: { edge: 'top', points: 25, everywhere: true },
  windows: { edge: 'bottom', points: 48, everywhere: true },
  linux: { edge: 'top', points: 32, everywhere: false },
};

const SEAM = 3;
const SETTLE = 180;
const INSET = 8;
const LINE = 320;

function bounds(monitors: Monitor[]) {
  const left = Math.min(...monitors.map((monitor) => monitor.frame.x));
  const top = Math.min(...monitors.map((monitor) => monitor.frame.y));
  const right = Math.max(...monitors.map((monitor) => monitor.frame.x + monitor.frame.w));
  const bottom = Math.max(...monitors.map((monitor) => monitor.frame.y + monitor.frame.h));
  return { left, top, width: right - left, height: bottom - top };
}

function useSettled(size: { width: number; height: number }) {
  const [settled, setSettled] = useState(size);
  const empty = settled.width === 0 || settled.height === 0;
  useEffect(() => {
    if (size.width === settled.width && size.height === settled.height) return;
    if (empty) {
      setSettled(size);
      return;
    }
    const timer = window.setTimeout(() => setSettled(size), SETTLE);
    return () => window.clearTimeout(timer);
  }, [size, settled, empty]);
  return settled;
}

function Picture({ src }: { src: string }) {
  const [shown, setShown] = useState(src);
  useEffect(() => {
    if (src === shown) return;
    let live = true;
    const next = new window.Image();
    next.src = src;
    next
      .decode()
      .catch(() => undefined)
      .then(() => {
        if (live) setShown(src);
      });
    return () => {
      live = false;
    };
  }, [src, shown]);
  return <img src={shown} alt="" draggable={false} decoding="async" className="absolute inset-0 size-full object-cover" />;
}

function IconMark({ rect, sx, sy }: { rect: Rect; sx: number; sy: number }) {
  const width = rect.w * sx;
  const height = rect.h * sy;
  const tile = Math.max(3, Math.min(width * 0.7, height * 0.62));
  const label = Math.max(1.5, height * 0.09);
  return (
    <div className="absolute flex flex-col items-center" style={{ left: rect.x * sx, top: rect.y * sy, width, height, gap: height * 0.08, paddingTop: height * 0.04 }}>
      <span className="block bg-paper/90 shadow-[0_0_0_1px_rgb(20_17_14/0.28)]" style={{ width: tile, height: tile, borderRadius: tile * 0.24 }} />
      <span className="block rounded-pill bg-paper/80 shadow-[0_0_0_1px_rgb(20_17_14/0.22)]" style={{ width: width * 0.74, height: label }} />
    </div>
  );
}

export function Desk({ monitors, system, empty, children }: { monitors: Monitor[]; system: System; empty?: Icon; children?: ReactNode }) {
  const Empty = empty;
  const [ref, size] = useSize<HTMLDivElement>();
  const settled = useSettled(size);
  const ratio = useRatio();
  const box = monitors.length > 0 ? bounds(monitors) : { left: 0, top: 0, width: 16, height: 10 };
  const fit = (area: { width: number; height: number }) => (area.width > 0 ? Math.min(area.width / box.width, area.height / box.height) : 0);
  const scale = fit(size);
  const asked = fit(settled);
  const offsetX = (size.width - box.width * scale) / 2;
  const offsetY = (size.height - box.height * scale) / 2;
  const seam = monitors.length > 1 ? SEAM : 0;
  const bar = BARS[system];
  const side = Math.max(0, Math.min(offsetX, (size.width - LINE) / 2)) + INSET;
  return (
    <div ref={ref} className="relative size-full">
      <figure aria-label={copy.desk} className="absolute inset-0 m-0">
        {scale > 0 && monitors.length === 0 && <div className="absolute rounded-[10px] bg-room-2 shadow-[inset_0_0_0_1px_rgb(243_236_220/0.08)]" style={{ left: offsetX, top: offsetY, width: box.width * scale, height: box.height * scale }} />}
        {scale > 0 &&
          monitors.map((monitor, index) => {
            const left = offsetX + (monitor.frame.x - box.left) * scale + seam;
            const top = offsetY + (monitor.frame.y - box.top) * scale + seam;
            const width = monitor.frame.w * scale - seam * 2;
            const height = monitor.frame.h * scale - seam * 2;
            const showBar = bar.everywhere || index === 0;
            const barHeight = Math.max(2, bar.points * scale);
            const places = monitor.places;
            return (
              <div key={monitor.id} data-screen className="absolute overflow-hidden rounded-[8px] bg-room-3 shadow-[0_0_0_1px_rgb(243_236_220/0.14)]" style={{ left, top, width, height }}>
                {monitor.picture && <Picture src={sized(monitor.picture, (monitor.frame.w * asked - seam * 2) * ratio, (monitor.frame.h * asked - seam * 2) * ratio)} />}
                {!monitor.picture && Empty && (
                  <div aria-hidden className="absolute inset-0 grid place-items-center text-paper/22">
                    <Empty weight="duotone" size={Math.min(width, height) * 0.22} />
                  </div>
                )}
                {showBar && <div aria-hidden data-depiction className={system === 'macos' ? 'absolute inset-x-0 bg-paper/40' : 'absolute inset-x-0 bg-ink/70'} style={{ [bar.edge]: 0, height: barHeight }} />}
                {places && places.width > 0 && places.height > 0 && (
                  <div aria-hidden data-depiction className="absolute inset-0">
                    {places.icons.map((icon, iconIndex) => (
                      <IconMark key={iconIndex} rect={icon} sx={width / places.width} sy={height / places.height} />
                    ))}
                  </div>
                )}
              </div>
            );
          })}
      </figure>
      <div className="absolute flex" style={{ left: side, right: side, bottom: offsetY + INSET }}>
        {children}
      </div>
    </div>
  );
}
