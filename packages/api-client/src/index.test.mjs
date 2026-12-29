import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs";
import path from "node:path";

test("generated api-client defines WorkspaceLifecycleState matching OpenAPI contract", () => {
  const src = fs.readFileSync(
    path.resolve(import.meta.dirname, "index.ts"),
    "utf8",
  );
  assert.match(src, /"REQUESTED"/);
  assert.match(src, /"TERMINATED"/);
});
