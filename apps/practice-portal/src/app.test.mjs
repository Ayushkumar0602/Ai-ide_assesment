import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

test("practice-portal components enforce clean post-test debrief & launch contracts", () => {
  const dir = path.dirname(new URL(import.meta.url).pathname);
  const apiSrc = fs.readFileSync(path.join(dir, "api.ts"), "utf8");
  const analysisSrc = fs.readFileSync(path.join(dir, "AttemptAnalysisView.tsx"), "utf8");
  const catalogSrc = fs.readFileSync(path.join(dir, "CatalogView.tsx"), "utf8");

  assert.match(apiSrc, /buildCandidateIdeLaunchUrl/);
  assert.match(apiSrc, /practice_attempt_id/);
  assert.match(apiSrc, /return_url/);
  assert.match(analysisSrc, /Official Solution \(Locked\)/);
  assert.match(analysisSrc, /solution_unlocked/);
  assert.match(analysisSrc, /Run AI Coaching Debrief/);
  assert.match(catalogSrc, /Start Practice/);
  assert.match(catalogSrc, /Solve \/ Skip Guide/);
  assert.match(catalogSrc, /Hidden/);
  assert.match(catalogSrc, /Live Preview/);
});
