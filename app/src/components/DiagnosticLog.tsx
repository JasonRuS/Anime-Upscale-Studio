import { memo } from "react";

const errorLine = /^\s*(?:\[[^\]]+\]\s*)*(?:error\b|fatal\b|ошибка(?=[:\s]|$)|failed\b|\[error\]|\[fatal\])/iu;
const warningLine = /^\s*(?:\[[^\]]+\]\s*)*(?:warn(?:ing)?\b|предупреждение(?=[:\s]|$)|\[warn(?:ing)?\])/iu;

export const DiagnosticLog = memo(function DiagnosticLog({ text, label }: { text: string; label: string }) {
  const lines = text.split(/\r?\n/);
  return (
    <pre className="log-pre diagnostic-log" tabIndex={0} aria-label={label}>{lines.map((line, index) => (
      <span key={index} data-level={errorLine.test(line) ? "error" : warningLine.test(line) ? "warning" : undefined}>
        {line}{index < lines.length - 1 ? "\n" : ""}
      </span>
    ))}</pre>
  );
});
