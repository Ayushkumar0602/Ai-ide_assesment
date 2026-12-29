.PHONY: check check-rust check-ts check-contracts check-boundaries fmt test

check: fmt check-boundaries check-contracts check-rust check-ts

fmt:
	cargo fmt --all -- --check

check-boundaries:
	./scripts/check-domain-boundaries.sh

check-contracts:
	node ./scripts/check-contracts.mjs

check-rust:
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace

check-ts:
	pnpm -r typecheck
	pnpm -r build

test:
	cargo test --workspace
	pnpm -r test
