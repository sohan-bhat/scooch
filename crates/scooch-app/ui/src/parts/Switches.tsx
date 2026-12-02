import type { SwitchName, Switches as Values } from '~/backend/types';
import { Label } from '~/components/ui/label';
import { Switch } from '~/components/ui/switch';
import { copy } from '~/lib/copy';

const ORDER: SwitchName[] = ['glide', 'scenery', 'flip', 'predict'];

export function Switches({ values, onChange }: { values: Values; onChange: (name: SwitchName, on: boolean) => void }) {
  const shown = ORDER.filter((name) => values[name] !== undefined);
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-[20px] gap-y-[4px] px-[16px] pt-[2px] pb-[14px]">
      {shown.map((name) => {
        const id = `switch-${name}`;
        return (
          <div key={name} className="flex min-h-[1.5rem] items-center gap-[8px]">
            <Label htmlFor={id}>{copy.switch[name].label}</Label>
            <Switch id={id} checked={values[name] ?? false} onCheckedChange={(on) => onChange(name, on)} />
          </div>
        );
      })}
    </div>
  );
}
