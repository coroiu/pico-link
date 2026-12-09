import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../../lib/cn";

// shadcn/ui-style Button: CSS-variable-driven variants, hand-added (not
// via the shadcn CLI, to avoid a Radix/registry dependency this scaffold
// doesn't need yet) but following the same convention -- `cva` variants,
// `cn` merge, tokens from index.css's `--color-*` custom properties.
const buttonVariants = cva(
  "pl-btn inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        default: "pl-btn--default bg-primary text-primary-foreground hover:opacity-90",
        secondary: "pl-btn--secondary bg-secondary text-secondary-foreground hover:opacity-90",
        outline: "pl-btn--outline border border-border bg-transparent hover:bg-secondary",
        ghost: "pl-btn--ghost hover:bg-secondary",
      },
      size: {
        default: "pl-btn--md h-9 px-4 py-2",
        sm: "pl-btn--sm h-8 rounded-md px-3 text-xs",
        lg: "pl-btn--lg h-10 rounded-md px-8",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

export interface ButtonProps extends React.ComponentProps<"button">, VariantProps<typeof buttonVariants> {}

export function Button({ className, variant, size, ...props }: ButtonProps) {
  return <button className={cn(buttonVariants({ variant, size, className }))} {...props} />;
}
