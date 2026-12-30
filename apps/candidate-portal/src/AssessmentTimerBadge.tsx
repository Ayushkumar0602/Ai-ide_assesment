import { useEffect, useRef, useState } from "react";

interface AssessmentTimerBadgeProps {
  active: boolean;
  startedAt?: string | null;
  durationMinutes?: number;
  enforceExpiry: boolean;
  onExpired: () => void;
}

function formatTimer(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
}

export function computeRemainingSeconds(
  startedAt?: string | null,
  durationMinutes?: number,
): number {
  const total = Math.max(1, durationMinutes || 60) * 60;
  if (!startedAt) return total;
  const startedMs = new Date(startedAt).getTime();
  if (Number.isNaN(startedMs)) return total;
  const elapsed = Math.floor((Date.now() - startedMs) / 1000);
  return Math.max(0, total - Math.max(0, elapsed));
}

export function AssessmentTimerBadge({
  active,
  startedAt,
  durationMinutes,
  enforceExpiry,
  onExpired,
}: AssessmentTimerBadgeProps) {
  const [secondsLeft, setSecondsLeft] = useState(() =>
    computeRemainingSeconds(startedAt, durationMinutes),
  );
  const expiredSentRef = useRef(false);
  const onExpiredRef = useRef(onExpired);
  onExpiredRef.current = onExpired;

  useEffect(() => {
    expiredSentRef.current = false;
    setSecondsLeft(computeRemainingSeconds(startedAt, durationMinutes));
  }, [startedAt, durationMinutes, active]);

  useEffect(() => {
    if (!active) return;
    if (startedAt) {
      setSecondsLeft(computeRemainingSeconds(startedAt, durationMinutes));
      const timer = setInterval(() => {
        setSecondsLeft(computeRemainingSeconds(startedAt, durationMinutes));
      }, 1000);
      return () => clearInterval(timer);
    }
    const timer = setInterval(() => {
      setSecondsLeft((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => clearInterval(timer);
  }, [active, startedAt, durationMinutes]);

  useEffect(() => {
    if (!active || !enforceExpiry || !startedAt) return;
    if (secondsLeft > 0 || expiredSentRef.current) return;
    expiredSentRef.current = true;
    onExpiredRef.current();
  }, [active, enforceExpiry, startedAt, secondsLeft]);

  return (
    <span
      style={{
        fontFamily: '"JetBrains Mono", monospace',
        fontSize: "12px",
        color: secondsLeft < 300 ? "#f45d5d" : "#9aa4b2",
        paddingLeft: "4px",
      }}
      title="Time Remaining"
    >
      {formatTimer(secondsLeft)}
    </span>
  );
}
