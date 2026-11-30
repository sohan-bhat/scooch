import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "~/lib/cn"

const buttonVariants = cva(
  "relative inline-flex shrink-0 cursor-pointer items-center justify-center gap-2.5 font-semibold whitespace-nowrap select-none transition-colors duration-(--duration-press) active:translate-y-px disabled:pointer-events-none disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-pad [&_svg]:pointer-events-none [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        pill: "rounded-pill bg-lamp text-ink shadow-[inset_0_-2px_0_rgb(20_17_14/0.25)] hover-fine:bg-lamp-hot active:bg-lamp active:shadow-none",
        quiet: "rounded-field bg-room-3 text-paper shadow-[inset_0_0_0_1px_rgb(243_236_220/0.12)] hover-fine:bg-steel active:bg-room-2",
      },
      size: {
        sm: "min-h-10 px-5 text-[0.9375rem] [&_svg]:size-[1.1em]",
        md: "min-h-12 px-6 text-base [&_svg]:size-[1.15em]",
      },
    },
    defaultVariants: {
      variant: "pill",
      size: "md",
    },
  }
)

function Button({ className, variant = "pill", size = "md", ...props }: React.ComponentProps<"button"> & VariantProps<typeof buttonVariants>) {
  return <button data-slot="button" data-variant={variant} data-size={size} className={cn(buttonVariants({ variant, size, className }))} {...props} />
}

export { Button }
