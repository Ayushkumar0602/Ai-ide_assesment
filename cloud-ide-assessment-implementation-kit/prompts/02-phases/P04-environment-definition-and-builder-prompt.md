# P4 — Environment Definition and Builder Prompt

```text
Implement the environment-definition and preparation pipeline as a bounded vertical slice.

Inputs:
- Immutable repository artifact and digest.
- Recruiter-provided environment hints.
- Supported runtime catalog.
- Versioned EnvironmentDefinition schema.

Required pipeline:
1. Safely unpack repository.
2. Detect languages, lockfiles, package managers, build tools, and likely services.
3. Produce a confidence-scored proposal, not an automatically trusted command list.
4. Require recruiter approval for uncertain/unsupported requirements.
5. Validate manifest against JSON Schema and policy.
6. Run environment build in a restricted build sandbox.
7. Apply build resource/time/network limits.
8. Build OCI image and record immutable digest.
9. Run health/smoke tests.
10. Store build logs, SBOM/provenance references, and validation outcome.

Security requirements:
- Reject archive traversal, absolute paths, escaping symlinks, oversized files, excessive file count, and decompression bombs.
- Never mount host Docker socket or provide production credentials.
- Never run privileged build containers.
- Never execute arbitrary README commands as trusted configuration.
- Parse only an allowlisted subset of Dockerfile/Compose/devcontainer capabilities.
- Use approved package proxies.

Create tests for malformed ZIP, symlink escape, untrusted Compose, unsupported runtime, lockfile mismatch, cache hit/miss, and reproducible image digest behavior.
```

---
