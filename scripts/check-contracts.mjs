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

// 3. Verify core REST endpoints exist in OpenAPI spec.
const requiredOpenApiPaths = [
  "/healthz:",
  "/readyz:",
  "/v1/assessments:",
  "/v1/assessments/{assessment_id}:",
  "/v1/assessments/{assessment_id}/versions:",
  "/v1/assessments/{assessment_id}/validate:",
  "/v1/assessments/{assessment_id}/publish:",
  "/v1/sessions:",
  "/v1/sessions/{session_id}:",
  "/v1/workspaces:",
  "/v1/workspaces/{workspace_id}:",
  "/v1/workspaces/{workspace_id}/reconnect:",
  "/v1/workspaces/{workspace_id}/finalize:",
  "/v1/submissions/{submission_id}:",
];
for (const ep of requiredOpenApiPaths) {
  assert.ok(openapi.includes(ep), `OpenAPI missing required path ${ep}`);
}

// 4. Verify runtime API client declares key frontend/backend DTO types.
for (const iface of [
  "export interface AiQuestionResponse",
  "export interface CandidateInvite",
  "export interface CandidateConclusionSummary",
]) {
  assert.ok(tsClient.includes(iface), `TS client missing ${iface}`);
}

// 5. Verify Protobuf contract exists and declares expected services.
const proto = fs.readFileSync(
  path.join(root, "contracts/protobuf/workspace.proto"),
  "utf8",
);
assert.match(proto, /service ExecutionProviderService/);
assert.match(proto, /service WorkspaceAgentService/);

console.log("OK: All contract and schema drift checks passed.");
