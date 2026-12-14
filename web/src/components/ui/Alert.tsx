import type * as React from "react";
import "./ui.css";

interface AlertProps {
  tone: "warn" | "error";
  title: React.ReactNode;
  children?: React.ReactNode;
  /** A button or two, under the text. */
  actions?: React.ReactNode;
}

/** A plain sentence about something wrong: the badge and the edge carry the tone, the words are ink. */
export function Alert({ tone, title, children, actions }: AlertProps) {
  return (
    <div role="alert" className={`field pl-alert pl-alert--${tone}`}>
      <span className="pl-badge" aria-hidden="true">
        !
      </span>
      <div className="min-w-0 flex-1">
        <p className="font-semibold">{title}</p>
        {children ? <div className="field-text">{children}</div> : null}
        {actions ? <div className="mt-2 flex flex-wrap gap-2">{actions}</div> : null}
      </div>
    </div>
  );
}
