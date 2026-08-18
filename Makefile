CARGO ?= cargo
MSRV ?= 1.88.0

.PHONY: help check submission-check format lint test doctest release-test msrv-test docs evidence-test supply-chain

help:
	@printf '%-24s%s\n' \
	  'make check' 'Run the complete offline review gate' \
	  'make submission-check' 'Run every local submission gate' \
	  'make docs' 'Build warning-free public and internal Rust documentation' \
	  'make doctest' 'Execute Rust documentation examples' \
	  'make evidence-test' 'Prove evidence recomputation preserves originals' \
	  'make release-test' 'Run every test with release optimizations' \
	  'make msrv-test' 'Run every test and doctest on the minimum Rust version' \
	  'make supply-chain' 'Check dependency policy and current advisories'

check: format lint test doctest docs evidence-test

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
	RUSTFLAGS='-D warnings' rustup run $(MSRV) $(CARGO) test --locked --workspace --all-targets
	RUSTDOCFLAGS='-D warnings' rustup run $(MSRV) $(CARGO) test --locked --workspace --doc

docs:
	RUSTDOCFLAGS='-D warnings' $(CARGO) doc --locked --workspace --no-deps --document-private-items

evidence-test:
	python3 -m unittest discover -s evidence/tests -p 'test_*.py'

supply-chain:
	$(CARGO) deny check
	$(CARGO) audit
