import * as React from "react"
import { Switch as SwitchPrimitive } from "radix-ui"
import { cn } from "~/lib/cn"

function Switch({ className, ...props }: React.ComponentProps<typeof SwitchPrimitive.Root>) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        "peer relative inline-flex h-[1.125rem] w-[1.875rem] shrink-0 cursor-pointer items-center rounded-pill bg-room-3 p-[0.125rem] shadow-[inset_0_0_0_1px_rgb(243_236_220/0.18)] outline-none hover-fine:shadow-[inset_0_0_0_1px_rgb(243_236_220/0.32)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-pad disabled:cursor-not-allowed disabled:opacity-50 data-[state=checked]:bg-paper data-[state=checked]:shadow-none",
        className
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className="pointer-events-none block size-[0.875rem] rounded-pill bg-plastic transition-transform duration-(--duration-press) ease-(--ease-out) data-[state=checked]:translate-x-[0.75rem] data-[state=checked]:bg-ink"
      />
    </SwitchPrimitive.Root>
  )
}

export { Switch }
