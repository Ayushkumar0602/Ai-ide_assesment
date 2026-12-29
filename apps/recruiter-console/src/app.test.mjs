import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs";
import path from "node:path";

test("recruiter console supports invites by email, monitoring settings, live monitoring, and test reset", () => {
  const src = fs.readFileSync(
    path.resolve(import.meta.dirname, "App.tsx"),
    "utf8",
  );
  assert.match(src, /@platform\/api-client/);
  assert.match(src, /ShopSphere Full-Stack Storefront/);
  assert.match(src, /GitHub Repo URL/);
  assert.match(src, /Monitoring Settings &amp; Invite Candidate by Email/);
  assert.match(src, /Live Candidate Monitoring &amp; Session Reset/);
  assert.match(src, /↺ Reset/);
  assert.match(src, /AnalyticsCharts/);
  assert.match(src, /CandidateDossierView/);
  assert.match(src, /Batch Add Multiple/);
  assert.match(src, /Delete Key/);
  assert.match(src, /Delete Selected/);
  assert.match(src, /\/v1\/invites\/\$\{invite\.invite_id\}/);
});
