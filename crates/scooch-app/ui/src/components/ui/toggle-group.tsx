import * as React from "react"
import { ToggleGroup as ToggleGroupPrimitive } from "radix-ui"
import { cn } from "~/lib/cn"

function ToggleGroup({ className, ...props }: React.ComponentProps<typeof ToggleGroupPrimitive.Root>) {
  return <ToggleGroupPrimitive.Root data-slot="toggle-group" className={cn("flex items-center gap-2", className)} {...props} />
}

function ToggleGroupItem({ className, ...props }: React.ComponentProps<typeof ToggleGroupPrimitive.Item>) {
  return (
    <ToggleGroupPrimitive.Item
      data-slot="toggle-group-item"
      className={cn(
        "relative shrink-0 cursor-pointer overflow-hidden rounded-[8px] bg-room-3 outline-none hover-fine:shadow-[0_0_0_2px_var(--color-room),0_0_0_3.5px_var(--color-steel-2)] active:opacity-80 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-pad data-[state=on]:shadow-[0_0_0_2px_var(--color-room),0_0_0_3.5px_var(--color-paper)]",
        className
      )}
      {...props}
    />
  )
}

export { ToggleGroup, ToggleGroupItem }
