import type { ReactNode } from "react";

export function WizardDisclosure({ title, children, hint }: {
  title: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <details className="wizard-disclosure">
      <summary>
        <span>{title}</span>
        {hint && <small>{hint}</small>}
      </summary>
      <div className="wizard-disclosure-body">{children}</div>
    </details>
  );
}
