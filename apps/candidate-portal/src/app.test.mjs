import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs";
import path from "node:path";

test("candidate portal matches HackerRank assessment layout, resizable panes, Monaco editor, xterm terminal, preview, tests, and read-only AI", () => {
  const appSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "App.tsx"),
    "utf8",
  );
  const termSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "TerminalDrawer.tsx"),
    "utf8",
  );

  assert.match(appSrc, /@monaco-editor\/react/);
  assert.match(appSrc, /split-handle-v/);
  assert.match(appSrc, /split-handle-h/);
  assert.match(appSrc, /QUESTION DESCRIPTION/);
  assert.match(appSrc, /EXPLORER/);
  assert.match(appSrc, /Run Tests/);
  assert.match(appSrc, /Add Context/);
  assert.match(appSrc, /Start Preview/);
  assert.match(appSrc, /Public Test Cases/);
  assert.match(appSrc, /Hidden Test Cases/);
  assert.match(appSrc, /Read-Only/);
  assert.match(appSrc, /db\/schema\.sql/);
  assert.match(appSrc, /Candidate Assessment Sign-In/);
  assert.match(appSrc, /Agree & Start Test/);
  assert.match(appSrc, /Reset Code to Starter/);
  assert.match(appSrc, /Agent \(Read-Only\)/);
  assert.match(appSrc, /Submit/);
  assert.match(appSrc, /ai-live-activity/);
  assert.match(appSrc, /Revert All/);
  assert.match(appSrc, /assessment-conclusion/);
  assert.match(appSrc, /candidate_conclusion/);
  assert.match(appSrc, /\/ai\/ws/);
  assert.doesNotMatch(appSrc, /0 containers/);
  assert.match(termSrc, /@xterm\/xterm/);
  assert.match(termSrc, /terminal\/ws/);
});
