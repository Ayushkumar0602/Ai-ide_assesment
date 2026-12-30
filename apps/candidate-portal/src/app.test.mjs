import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs";
import path from "node:path";

test("candidate portal matches HackerRank assessment layout, resizable panes, Monaco editor, xterm terminal, preview, tests, and Antigravity-grade AI pane", () => {
  const appSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "App.tsx"),
    "utf8",
  );
  const aiPaneSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "AiAssistantPane.tsx"),
    "utf8",
  );
  const mdSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "MarkdownProse.tsx"),
    "utf8",
  );
  const termSrc = fs.readFileSync(
    path.resolve(import.meta.dirname, "TerminalDrawer.tsx"),
    "utf8",
  );
  const combinedUi = `${appSrc}\n${aiPaneSrc}\n${mdSrc}`;

  assert.match(appSrc, /@monaco-editor\/react/);
  assert.match(appSrc, /split-handle-v/);
  assert.match(appSrc, /split-handle-h/);
  assert.match(appSrc, /QUESTION DESCRIPTION/);
  assert.match(appSrc, /EXPLORER/);
  assert.match(appSrc, /Run Tests/);
  assert.match(combinedUi, /Add Context/);
  assert.match(appSrc, /Start Preview/);
  assert.match(appSrc, /Public Test Cases/);
  assert.match(appSrc, /Hidden Test Cases/);
  assert.match(combinedUi, /Read-Only/);
  assert.match(appSrc, /db\/schema\.sql/);
  assert.match(appSrc, /Candidate Assessment Sign-In/);
  assert.match(appSrc, /Agree & Start Test/);
  assert.match(appSrc, /Reset Code to Starter/);
  assert.match(combinedUi, /Agent \(Read-Only Inspector\)/);
  assert.match(appSrc, /Submit/);
  assert.match(combinedUi, /ai-live-activity/);
  assert.match(combinedUi, /Revert All/);
  assert.match(combinedUi, /computeUnifiedDiff/);
  assert.match(appSrc, /assessment-conclusion/);
  assert.match(appSrc, /candidate_conclusion/);
  assert.match(appSrc, /submitFinalAssessment/);
  assert.match(appSrc, /tryHandleClosedSessionError/);
  assert.match(appSrc, /TEST FINISHED/);
  assert.match(appSrc, /\/ai\/ws/);
  assert.match(combinedUi, /nvidia\/nemotron-3\.5-super-vl-120b-a12b/);
  assert.match(combinedUi, /ai-model-select/);
  assert.match(combinedUi, /Partial Progress Preserved/);
  assert.match(appSrc, /history: historyPayload/);
  assert.doesNotMatch(appSrc, /0 containers/);
  assert.doesNotMatch(combinedUi, /You are not allowed to rate this product without purchasing it/);
  assert.match(termSrc, /@xterm\/xterm/);
  assert.match(termSrc, /terminal\/ws/);
  assert.match(termSrc, /HOME=\/workspace/);
});
