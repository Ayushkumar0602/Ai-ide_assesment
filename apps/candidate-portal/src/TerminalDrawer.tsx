import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

interface TerminalDrawerProps {
  apiBase: string;
  workspaceId: string;
  token: string;
  height: number;
  onStatusChange?: (active: boolean) => void;
  onClose: () => void;
}

export function TerminalDrawer({
  apiBase,
  workspaceId,
  token,
  height,
  onStatusChange,
  onClose,
}: TerminalDrawerProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const onStatusChangeRef = useRef(onStatusChange);
  onStatusChangeRef.current = onStatusChange;
  const [connState, setConnState] = useState<"connecting" | "connected" | "closed" | "error">(
    "connecting",
  );
  const [statusMessage, setStatusMessage] = useState("Starting shell...");

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;

    const term = new Terminal({
      cursorBlink: true,
      fontSize: 12,
      fontFamily: '"JetBrains Mono", Menlo, Monaco, Consolas, monospace',
      theme: {
        background: "#0a0c10",
        foreground: "#e6edf3",
        cursor: "#4f9cf9",
        selectionBackground: "#264f78",
      },
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(el);
    fitAddon.fit();
    fitRef.current = fitAddon;
    termRef.current = term;

    const wsBase = apiBase.replace(/^http/, "ws");
    const ws = new WebSocket(`${wsBase}/v1/workspaces/${workspaceId}/terminal/ws`);
    wsRef.current = ws;

    ws.onopen = () => {
      ws.send(
        JSON.stringify({
          type: "auth",
          token,
          rows: term.rows,
          cols: term.cols,
        }),
      );
    };

    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(String(ev.data)) as {
          type: string;
          data?: string;
          message?: string;
        };
        if (msg.type === "ready") {
          setConnState("connected");
          setStatusMessage("sh");
          onStatusChangeRef.current?.(true);
        } else if (msg.type === "output" && msg.data) {
          term.write(msg.data);
        } else if (msg.type === "error") {
          setConnState("error");
          setStatusMessage(msg.message ?? "Error");
          term.write(`\r\n\x1b[31m${msg.message ?? "Terminal connection failed"}\x1b[0m\r\n`);
        }
      } catch {
        term.write(String(ev.data));
      }
    };

    ws.onerror = () => {
      setConnState("error");
      setStatusMessage("Disconnected");
      onStatusChangeRef.current?.(false);
    };

    ws.onclose = () => {
      setConnState("closed");
      setStatusMessage("Closed");
      onStatusChangeRef.current?.(false);
    };

    const dataSub = term.onData((data) => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: "input", data }));
      }
    });

    const resizeObserver = new ResizeObserver(() => {
      try {
        fitAddon.fit();
        if (ws.readyState === WebSocket.OPEN) {
          ws.send(
            JSON.stringify({
              type: "resize",
              rows: term.rows,
              cols: term.cols,
            }),
          );
        }
      } catch {
        // ignore transient resize
      }
    });
    resizeObserver.observe(el);

    return () => {
      resizeObserver.disconnect();
      dataSub.dispose();
      onStatusChangeRef.current?.(false);
      if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
        ws.close();
      }
      term.dispose();
    };
  }, [apiBase, workspaceId, token]);

  useEffect(() => {
    try {
      fitRef.current?.fit();
      const ws = wsRef.current;
      const term = termRef.current;
      if (ws && term && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: "resize", rows: term.rows, cols: term.cols }));
      }
    } catch {
      // ignore
    }
  }, [height]);

  return (
    <div
      data-testid="terminal-drawer"
      style={{
        height: `${height}px`,
        background: "#0a0c10",
        display: "flex",
        flexDirection: "column",
        flexShrink: 0,
      }}
    >
      <div
        style={{
          height: "28px",
          padding: "0 12px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg-panel)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          fontSize: "11px",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
          <span style={{ fontWeight: 700, color: "#e6edf3", letterSpacing: "0.03em" }}>
            TERMINAL
          </span>
          <span
            style={{
              fontSize: "11px",
              color:
                connState === "connected"
                  ? "#27d96b"
                  : connState === "error"
                    ? "#f45d5d"
                    : "#8b949e",
            }}
          >
            ● {statusMessage}
          </span>
        </div>
        <button
          type="button"
          title="Close Terminal"
          onClick={onClose}
          style={{
            background: "transparent",
            border: "none",
            color: "#8b949e",
            cursor: "pointer",
            fontSize: "15px",
            lineHeight: 1,
            padding: "2px 4px",
          }}
        >
          ×
        </button>
      </div>
      <div
        ref={containerRef}
        style={{ flex: 1, minHeight: 0, padding: "6px 10px", overflow: "hidden" }}
      />
    </div>
  );
}
