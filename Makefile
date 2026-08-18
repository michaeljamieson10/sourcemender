CARGO ?= cargo
MSRV ?= 1.88.0

.PHONY: help check submission-check format lint test doctest release-test msrv-test docs supply-chain

help:
	@printf '%-24s%s\n' \
	  'make check' 'Run the complete offline review gate' \
	  'make submission-check' 'Run every local submission gate' \
	  'make doctest' 'Execute Rust documentation examples' \
	  'make release-test' 'Run every test with release optimizations' \
	  'make msrv-test' 'Run every test and doctest on the minimum Rust version' \
	  'make supply-chain' 'Check dependency policy and current advisories'

check: format lint test doctest docs

submission-check: check release-test msrv-test supply-chain

format:
	$(CARGO) fmt --all -- --check

lint:
	$(CARGO) clippy --locked --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --locked --workspace --all-targets

doctest:
	$(CARGO) test --locked --workspace --doc

release-test:
	$(CARGO) test --locked --workspace --all-targets --release

msrv-test:
	rustup run $(MSRV) $(CARGO) test --locked --workspace --all-targets
	rustup run $(MSRV) $(CARGO) test --locked --workspace --doc

docs:
	RUSTDOCFLAGS='-D warnings' $(CARGO) doc --locked --workspace --no-deps

supply-chain:
	$(CARGO) deny check
	$(CARGO) audit
