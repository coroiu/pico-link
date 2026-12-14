import type * as React from "react";
import "./ui.css";

/** Every page has exactly one h1; the shell focuses it after navigation. */
export function PageHead({ title, hidden, children }: { title: string; /** Heading for assistive technology only (Home). */ hidden?: boolean; children?: React.ReactNode }) {
  if (hidden) {
    return (
      <h1 className="sr-only" tabIndex={-1}>
        {title}
      </h1>
    );
  }
  return (
    <div className="field pl-pagehead">
      <h1 className="field-title" tabIndex={-1}>
        {title}
      </h1>
      {children}
    </div>
  );
}
