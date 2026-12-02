import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "~/lib/cn"

const buttonVariants = cva(
  "relative inline-flex min-h-[1.75rem] shrink-0 cursor-pointer items-center justify-center gap-2 rounded-full px-[0.875rem] text-[0.8125rem] font-semibold whitespace-nowrap select-none transition-colors duration-(--duration-press) active:translate-y-px disabled:pointer-events-none disabled:opacity-50 aria-disabled:pointer-events-none aria-disabled:opacity-70 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-pad [&_svg]:pointer-events-none [&_svg]:size-[1.1em] [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        pill: "bg-lamp text-ink shadow-[inset_0_-2px_0_rgb(20_17_14/0.25)] hover-fine:bg-lamp-hot active:bg-lamp active:shadow-none",
        quiet: "bg-room-3 text-paper shadow-[inset_0_0_0_1px_rgb(243_236_220/0.12)] hover-fine:bg-steel active:bg-room-2",
      },
    },
    defaultVariants: {
      variant: "pill",
    },
  }
)

function Button({ className, variant = "pill", ...props }: React.ComponentProps<"button"> & VariantProps<typeof buttonVariants>) {
  return <button data-slot="button" data-variant={variant} className={cn(buttonVariants({ variant, className }))} {...props} />
}

export { Button }
