import { useState } from "react";

interface MarkdownProseProps {
  markdown: string;
  availablePaths?: string[];
  onOpenFile?: (path: string) => void;
  compact?: boolean;
}

const FILE_EXT_RE =
  /^[a-zA-Z0-9_./-]+\.(py|js|jsx|ts|tsx|cpp|cc|h|hpp|java|sql|json|md|sh|xml|yml|yaml|ini)(?::(\d+)(?:-\d+)?)?$/;

function codeLanguageLabel(lang: string): { badge: string; color: string } {
  const l = lang.trim().toLowerCase();
  if (l === "py" || l === "python") return { badge: "PY", color: "#4ade80" };
  if (l === "cpp" || l === "c++" || l === "cc") return { badge: "C++", color: "#60a5fa" };
  if (l === "java") return { badge: "JAVA", color: "#fb923c" };
  if (l === "ts" || l === "tsx" || l === "typescript") return { badge: "TS", color: "#38bdf8" };
  if (l === "js" || l === "jsx" || l === "javascript") return { badge: "JS", color: "#facc15" };
  if (l === "json") return { badge: "JSON", color: "#e2a832" };
  if (l === "sql") return { badge: "SQL", color: "#38bdf8" };
  if (l === "sh" || l === "bash" || l === "zsh") return { badge: "SH", color: "#a3e635" };
  return { badge: l ? l.toUpperCase() : "CODE", color: "#94a3b8" };
}

function renderInlineTokens(
  text: string,
  availablePaths?: string[],
  onOpenFile?: (path: string) => void,
) {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
  return parts.map((part, idx) => {
    if (part.startsWith("`") && part.endsWith("`")) {
      const inner = part.slice(1, -1);
      const fileMatch = inner.match(FILE_EXT_RE);
      const barePath = inner.split(":")[0] ?? "";
      const isKnownPath =
        Boolean(onOpenFile) &&
        Boolean(fileMatch) &&
        (!availablePaths ||
          availablePaths.length === 0 ||
          availablePaths.some((p) => p === barePath || p.endsWith(`/${barePath}`)));

      if (isKnownPath && onOpenFile) {
        const matched =
          availablePaths?.find((p) => p === barePath || p.endsWith(`/${barePath}`)) ?? barePath;
        return (
          <button
            key={idx}
            type="button"
            className="md-file-chip"
            title={`Open ${matched}`}
            onClick={() => onOpenFile(matched)}
          >
            {inner}
          </button>
        );
      }
      return (
        <code key={idx} className="md-inline-code">
          {inner}
        </code>
      );
    }
    if (part.startsWith("**") && part.endsWith("**")) {
      return (
        <strong key={idx} style={{ color: "#f0f6fc", fontWeight: 600 }}>
          {part.slice(2, -2)}
        </strong>
      );
    }
    return <span key={idx}>{part}</span>;
  });
}

function CodeFenceBlock({
  lang,
  code,
  onOpenFile,
  availablePaths,
}: {
  lang: string;
  code: string;
  onOpenFile?: (path: string) => void;
  availablePaths?: string[];
}) {
  const [copied, setCopied] = useState(false);
  const meta = codeLanguageLabel(lang);
  const firstLineComment = code.split("\n")[0]?.trim() ?? "";
  const fileHintMatch = firstLineComment.match(
    /(?:\/\/|#|--)\s*([a-zA-Z0-9_./-]+\.[a-zA-Z0-9]+)/,
  );
  const hintedPath = fileHintMatch?.[1];
  const matchedFile =
    hintedPath && availablePaths?.find((p) => p === hintedPath || p.endsWith(`/${hintedPath}`));

  return (
    <div className="md-code-card">
      <div className="md-code-header">
        <span style={{ display: "inline-flex", alignItems: "center", gap: "7px" }}>
          <span
            style={{
              fontSize: "9.5px",
              fontWeight: 800,
              fontFamily: "monospace",
              color: meta.color,
              background: "rgba(255,255,255,0.05)",
              padding: "1px 5px",
              borderRadius: "4px",
            }}
          >
            {meta.badge}
          </span>
          <span style={{ color: "#c9d1d9", fontWeight: 600, fontSize: "11px" }}>
            {matchedFile ?? (lang.trim() || "Snippet")}
          </span>
        </span>
        <div style={{ display: "flex", gap: "5px" }}>
          {matchedFile && onOpenFile && (
            <button
              type="button"
              className="md-code-btn"
              onClick={() => onOpenFile(matchedFile)}
            >
              Open
            </button>
          )}
          <button
            type="button"
            className="md-code-btn"
            style={{ color: copied ? "#4ade80" : "#79c0ff" }}
            onClick={() => {
              void navigator.clipboard?.writeText(code);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            }}
          >
            {copied ? "Copied ✓" : "Copy"}
          </button>
        </div>
      </div>
      <pre className="md-code-pre">{code}</pre>
    </div>
  );
}

function parseTableBlock(lines: string[], startIdx: number): { rows: string[][]; nextIdx: number } | null {
  const headerLine = lines[startIdx]?.trim() ?? "";
  const sepLine = lines[startIdx + 1]?.trim() ?? "";
  if (!headerLine.includes("|") || !/^\|?[\s:-]+\|/.test(sepLine)) {
    return null;
  }
  const splitRow = (ln: string) =>
    ln
      .replace(/^\|/, "")
      .replace(/\|$/, "")
      .split("|")
      .map((c) => c.trim());

  const rows: string[][] = [splitRow(headerLine)];
  let i = startIdx + 2;
  while (i < lines.length) {
    const line = lines[i]?.trim() ?? "";
    if (!line || !line.includes("|")) break;
    rows.push(splitRow(line));
    i += 1;
  }
  return { rows, nextIdx: i };
}

export function MarkdownProse({
  markdown,
  availablePaths,
  onOpenFile,
  compact = false,
}: MarkdownProseProps) {
  const segments = markdown.split(/(```[\s\S]*?```)/g);

  return (
    <div className={`desc-markdown ${compact ? "compact" : ""}`}>
      {segments.map((seg, segIdx) => {
        if (seg.startsWith("```") && seg.endsWith("```")) {
          const inner = seg.slice(3, -3);
          const firstNl = inner.indexOf("\n");
          const lang = firstNl >= 0 ? inner.slice(0, firstNl).trim() : "";
          const code = (firstNl >= 0 ? inner.slice(firstNl + 1) : inner).trimEnd();
          return (
            <CodeFenceBlock
              key={segIdx}
              lang={lang}
              code={code}
              availablePaths={availablePaths}
              onOpenFile={onOpenFile}
            />
          );
        }

        const lines = seg.split("\n");
        const nodes: React.ReactNode[] = [];
        let i = 0;
        while (i < lines.length) {
          const raw = lines[i] ?? "";
          const trimmed = raw.trim();
          if (!trimmed) {
            i += 1;
            continue;
          }

          const table = parseTableBlock(lines, i);
          if (table) {
            const [head, ...body] = table.rows;
            nodes.push(
              <div key={`${segIdx}-tbl-${i}`} className="md-table-wrap">
                <table className="md-table">
                  <thead>
                    <tr>
                      {head?.map((cell, cIdx) => (
                        <th key={cIdx}>{renderInlineTokens(cell, availablePaths, onOpenFile)}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {body.map((row, rIdx) => (
                      <tr key={rIdx}>
                        {row.map((cell, cIdx) => (
                          <td key={cIdx}>{renderInlineTokens(cell, availablePaths, onOpenFile)}</td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>,
            );
            i = table.nextIdx;
            continue;
          }

          if (trimmed === "---" || trimmed === "***") {
            nodes.push(<hr key={`${segIdx}-hr-${i}`} className="md-hr" />);
            i += 1;
            continue;
          }
          if (trimmed.startsWith("# ")) {
            nodes.push(
              <h1 key={`${segIdx}-h1-${i}`}>
                {renderInlineTokens(trimmed.slice(2), availablePaths, onOpenFile)}
              </h1>,
            );
            i += 1;
            continue;
          }
          if (trimmed.startsWith("## ")) {
            nodes.push(
              <h2 key={`${segIdx}-h2-${i}`}>
                {renderInlineTokens(trimmed.slice(3), availablePaths, onOpenFile)}
              </h2>,
            );
            i += 1;
            continue;
          }
          if (trimmed.startsWith("### ")) {
            nodes.push(
              <h3 key={`${segIdx}-h3-${i}`}>
                {renderInlineTokens(trimmed.slice(4), availablePaths, onOpenFile)}
              </h3>,
            );
            i += 1;
            continue;
          }
          if (trimmed.startsWith("> ")) {
            nodes.push(
              <blockquote key={`${segIdx}-bq-${i}`} className="md-blockquote">
                {renderInlineTokens(trimmed.slice(2), availablePaths, onOpenFile)}
              </blockquote>,
            );
            i += 1;
            continue;
          }
          if (trimmed.startsWith("- ") || trimmed.startsWith("* ") || /^\d+\.\s/.test(trimmed)) {
            const numMatch = trimmed.match(/^(\d+\.)\s/);
            const prefix = numMatch ? numMatch[1] : "•";
            const rest = trimmed.replace(/^([-*]|\d+\.)\s/, "");
            nodes.push(
              <div key={`${segIdx}-li-${i}`} className="md-list-item">
                <span className="md-list-bullet">{prefix}</span>
                <span>{renderInlineTokens(rest, availablePaths, onOpenFile)}</span>
              </div>,
            );
            i += 1;
            continue;
          }

          nodes.push(
            <p key={`${segIdx}-p-${i}`} style={{ margin: "0 0 6px" }}>
              {renderInlineTokens(trimmed, availablePaths, onOpenFile)}
            </p>,
          );
          i += 1;
        }
        return <div key={segIdx}>{nodes}</div>;
      })}
    </div>
  );
}
