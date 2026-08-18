CARGO ?= cargo

.PHONY: help check format lint test docs supply-chain

help:
	@printf '%s\n' \
	  'make check         Run the complete offline review gate' \
	  'make supply-chain  Check dependency policy and current advisories'

check: format lint test docs

format:
	$(CARGO) fmt --all -- --check

lint:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --workspace --all-targets

docs:
	RUSTDOCFLAGS='-D warnings' $(CARGO) doc --workspace --no-deps

supply-chain:
	$(CARGO) deny check
	$(CARGO) audit
