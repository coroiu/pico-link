import * as React from "react";
import { cn } from "../../lib/cn";
import "./ui.css";

interface CardProps extends Omit<React.ComponentProps<"section">, "title"> {
  /** Renders the card heading (h2) and labels the section with it. */
  title?: React.ReactNode;
}

/** A panel. No card inside a card: inner sections use `pl-group` (a hairline rule). */
export function Card({ title, className, children, ...props }: CardProps) {
  const id = React.useId();
  return (
    <section className={cn("field field-card min-w-0", className)} aria-labelledby={title ? id : undefined} {...props}>
      {title ? (
        <h2 id={id} className="field-card-title mb-2">
          {title}
        </h2>
      ) : null}
      {children}
    </section>
  );
}
