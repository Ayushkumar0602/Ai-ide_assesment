import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(scriptDir, "..");

// 1. Validate environment JSON Schema is well-formed JSON Draft 2020-12.
const schemaPath = path.join(
  root,
  "contracts/environment-schema/environment-definition.schema.json",
);
const schema = JSON.parse(fs.readFileSync(schemaPath, "utf8"));
assert.equal(schema.title, "EnvironmentDefinition");
assert.equal(schema.additionalProperties, false);

// 2. Verify OpenAPI enums match packages/api-client/src/index.ts to prevent schema drift.
const openapi = fs.readFileSync(
  path.join(root, "contracts/openapi/initial-api.yaml"),
  "utf8",
);
const tsClient = fs.readFileSync(
  path.join(root, "packages/api-client/src/index.ts"),
  "utf8",
);

const expectedWorkspaceStates = [
  "REQUESTED",
  "RESERVED",
  "PROVISIONING",
  "READY",
  "ACTIVE",
  "DISCONNECTED",
  "DEGRADED",
  "RECOVERING",
  "FINALIZING",
  "FROZEN",
  "TERMINATING",
  "TERMINATED",
  "FAILED",
];

for (const state of expectedWorkspaceStates) {
  assert.ok(
    openapi.includes(`- ${state}`),
    `OpenAPI missing WorkspaceLifecycleState ${state}`,
  );
  assert.ok(
    tsClient.includes(`"${state}"`),
    `TS client missing WorkspaceLifecycleState ${state}`,
  );
}

const expectedAssessmentStates = [
  "DRAFT",
  "ANALYZING",
  "BUILDING",
  "VALIDATING",
  "READY",
  "PUBLISHED",
  "ARCHIVED",
];

for (const state of expectedAssessmentStates) {
  assert.ok(
    openapi.includes(`- ${state}`),
    `OpenAPI missing AssessmentLifecycleState ${state}`,
  );
  assert.ok(
    tsClient.includes(`"${state}"`),
    `TS client missing AssessmentLifecycleState ${state}`,
  );
}

// 3. Verify Protobuf contract exists and declares expected services.
const proto = fs.readFileSync(
  path.join(root, "contracts/protobuf/workspace.proto"),
  "utf8",
);
assert.match(proto, /service ExecutionProviderService/);
assert.match(proto, /service WorkspaceAgentService/);

console.log("OK: All contract and schema drift checks passed.");
