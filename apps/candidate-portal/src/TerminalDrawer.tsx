import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

interface TerminalDrawerProps {
  apiBase: string;
  workspaceId: string;
  token: string;
  height: number;
  runtimeLabel?: string;
  onStatusChange?: (active: boolean) => void;
  onClose: () => void;
}

export function TerminalDrawer({
  apiBase,
  workspaceId,
  token,
  height,
  runtimeLabel,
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
  const [reconnectTick, setReconnectTick] = useState(0);
  const attemptRef = useRef(0);
  const terminalErrorLockedRef = useRef(false);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;

    let disposed = false;
    let reconnectTimer: number | null = null;
    terminalErrorLockedRef.current = false;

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
      attemptRef.current = 0;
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
          setStatusMessage("Connected · /workspace");
          term.focus();
          onStatusChangeRef.current?.(true);
        } else if (msg.type === "output" && msg.data) {
          term.write(msg.data);
        } else if (msg.type === "error") {
          setConnState("error");
          const msgTxt = msg.message ?? "Terminal connection failed";
          setStatusMessage(msgTxt);
          const lower = msgTxt.toLowerCase();
          if (
            lower.includes("locked") ||
            lower.includes("submitted") ||
            lower.includes("forbidden") ||
            lower.includes("disabled")
          ) {
            terminalErrorLockedRef.current = true;
          }
          term.write(`\r\n\x1b[31m${msgTxt}\x1b[0m\r\n`);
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
      onStatusChangeRef.current?.(false);
      if (!disposed && !terminalErrorLockedRef.current && attemptRef.current < 5) {
        const delayMs = Math.min(8000, 1000 * 2 ** attemptRef.current);
        attemptRef.current += 1;
        setStatusMessage(`Reconnecting in ${Math.round(delayMs / 1000)}s...`);
        reconnectTimer = window.setTimeout(() => {
          if (!disposed) {
            setReconnectTick((n) => n + 1);
          }
        }, delayMs);
      } else {
        setStatusMessage("Closed");
      }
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
      disposed = true;
      if (reconnectTimer !== null) window.clearTimeout(reconnectTimer);
      resizeObserver.disconnect();
      dataSub.dispose();
      onStatusChangeRef.current?.(false);
      if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
        ws.close();
      }
      term.dispose();
    };
  }, [apiBase, workspaceId, token, reconnectTick]);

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
          height: "30px",
          padding: "0 12px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg-panel)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          fontSize: "11px",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "10px", minWidth: 0 }}>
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
          <span
            style={{
              fontSize: "10px",
              color: "#8b949e",
              background: "rgba(139,148,158,0.12)",
              border: "1px solid rgba(139,148,158,0.22)",
              borderRadius: "4px",
              padding: "1px 6px",
              whiteSpace: "nowrap",
              overflow: "hidden",
              textOverflow: "ellipsis",
            }}
            title="Sandbox terminal opens at /workspace (HOME=/workspace). Isolated container without external network."
          >
            {runtimeLabel ? `${runtimeLabel} · ` : ""}HOME=/workspace
          </span>
          <span className="hide-sm" style={{ fontSize: "10px", color: "#6e7681" }}>
            Ctrl+C cancel · Ctrl+L clear
          </span>
          {(connState === "closed" || connState === "error") && (
            <button
              type="button"
              onClick={() => {
                attemptRef.current = 0;
                terminalErrorLockedRef.current = false;
                setConnState("connecting");
                setStatusMessage("Reconnecting...");
                setReconnectTick((n) => n + 1);
              }}
              style={{
                background: "rgba(79,156,249,0.14)",
                border: "1px solid rgba(79,156,249,0.4)",
                color: "#7bb8ff",
                borderRadius: "4px",
                padding: "1px 6px",
                fontSize: "10px",
                cursor: "pointer",
              }}
            >
              Reconnect
            </button>
          )}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
          <button
            type="button"
            title="Clear terminal screen"
            onClick={() => {
              termRef.current?.clear();
              termRef.current?.focus();
            }}
            style={{
              background: "transparent",
              border: "1px solid rgba(139,148,158,0.25)",
              color: "#8b949e",
              borderRadius: "4px",
              cursor: "pointer",
              fontSize: "10px",
              lineHeight: 1.4,
              padding: "1px 6px",
            }}
          >
            Clear
          </button>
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
      </div>
      <div
        ref={containerRef}
        onClick={() => termRef.current?.focus()}
        style={{ flex: 1, minHeight: 0, padding: "6px 10px", overflow: "hidden" }}
      />
    </div>
  );
}
