CARGO ?= cargo
MSRV ?= 1.88.0

.PHONY: help check submission-check format lint test release-test msrv-test docs supply-chain

help:
	@printf '%s\n' \
	  'make check         Run the complete offline review gate' \
	  'make submission-check  Run every local submission gate' \
	  'make release-test  Run every test with release optimizations' \
	  'make msrv-test     Run every test on the declared minimum Rust version' \
	  'make supply-chain  Check dependency policy and current advisories'

check: format lint test docs

submission-check: check release-test msrv-test supply-chain

format:
	$(CARGO) fmt --all -- --check

lint:
	$(CARGO) clippy --locked --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --locked --workspace --all-targets

release-test:
	$(CARGO) test --locked --workspace --all-targets --release

msrv-test:
	rustup run $(MSRV) $(CARGO) test --locked --workspace --all-targets

docs:
	RUSTDOCFLAGS='-D warnings' $(CARGO) doc --locked --workspace --no-deps

supply-chain:
	$(CARGO) deny check
	$(CARGO) audit
