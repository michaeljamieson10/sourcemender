CARGO ?= cargo

.PHONY: help check format lint test release-test docs supply-chain

help:
	@printf '%s\n' \
	  'make check         Run the complete offline review gate' \
	  'make release-test  Run every test with release optimizations' \
	  'make supply-chain  Check dependency policy and current advisories'

check: format lint test docs

format:
	$(CARGO) fmt --all -- --check

lint:
	$(CARGO) clippy --locked --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --locked --workspace --all-targets

release-test:
	$(CARGO) test --locked --workspace --all-targets --release

docs:
	RUSTDOCFLAGS='-D warnings' $(CARGO) doc --locked --workspace --no-deps

supply-chain:
	$(CARGO) deny check
	$(CARGO) audit
