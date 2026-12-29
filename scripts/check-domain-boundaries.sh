#!/usr/bin/env bash
set -euo pipefail

# Enforces AGENTS.md rule: domain crates must not depend on HTTP frameworks,
# databases, Kubernetes SDKs, NATS clients, Redis, or cloud SDKs.
forbidden_pattern='(axum|actix|tower|sqlx|diesel|sea-orm|redis|async-nats|nats|kube|k8s-openapi|aws-sdk|rusoto|reqwest|tonic)'

tree_out=$(cargo tree -p control-plane-domain --edges normal)
if echo "$tree_out" | grep -E -q "$forbidden_pattern"; then
  echo "ERROR: Forbidden infrastructure dependency found in control-plane-domain:"
  echo "$tree_out" | grep -E "$forbidden_pattern"
  exit 1
fi

echo "OK: control-plane-domain dependency boundary verified."
