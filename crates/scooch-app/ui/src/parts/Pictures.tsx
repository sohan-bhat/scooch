import { Plus } from '@phosphor-icons/react';
import type { Picture } from '~/backend/types';
import { Button } from '~/components/ui/button';
import { ToggleGroup, ToggleGroupItem } from '~/components/ui/toggle-group';
import { copy } from '~/lib/copy';
import { sized, useCramped, useRatio } from '~/lib/sized';

const nameOf = (path: string) => path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, '').replace(/[-_]+/g, ' ') ?? path;

export function Pictures({ pictures, current, onUse, onPick }: { pictures: Picture[]; current: string | null; onUse: (path: string) => void; onPick: () => void }) {
  const ratio = useRatio();
  const [width, height] = useCramped() ? [96, 60] : [112, 70];
  return (
    <div className="strip min-h-0 w-full overflow-x-auto overflow-y-hidden">
      <div className="flex w-max items-center gap-[12px] px-[24px] pt-[8px] pb-[16px] cramped:px-[16px] cramped:pb-[12px]">
        <Button variant="quiet" onClick={onPick} className="min-h-[70px] min-w-[112px] flex-col gap-[4px] px-[10px] py-[6px] text-[0.8125rem] cramped:min-h-[60px] cramped:min-w-[96px]">
          <Plus weight="bold" aria-hidden />
          {copy.pictures.pick}
        </Button>
        <ToggleGroup className="gap-[12px]" type="single" value={current ?? ''} onValueChange={(path) => path && onUse(path)} aria-label={copy.pictures.label}>
          {pictures.map((picture) => (
            <ToggleGroupItem key={picture.path} value={picture.path} aria-label={nameOf(picture.path)} style={{ width, height }}>
              <img src={sized(picture.thumb, width * ratio, height * ratio)} alt="" draggable={false} loading="lazy" decoding="async" className="size-full object-cover" />
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
    </div>
  );
}
