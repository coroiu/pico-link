import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../../lib/cn";

// shadcn/ui-style Button (`cva` variants, `cn` merge), Field-only: the look
// (colour, border, radius, focus ring) comes from the `.field .pl-btn--*`
// rules in index.css, so a Button must sit inside a `field` scope. The
// `pl-btn--danger` hook (add it through className) makes the label err-text.
const buttonVariants = cva(
  "pl-btn inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium transition-colors disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        default: "pl-btn--default hover:opacity-90",
        secondary: "pl-btn--secondary hover:opacity-90",
        outline: "pl-btn--outline",
        ghost: "pl-btn--ghost",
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
