# sshtui — build / test / install helpers
#
#   make            build a release binary
#   make test       run the test suite
#   make install    install into ~/.cargo/bin via cargo
#   make local      build + symlink into ~/.local/bin (matches the rest of your tools)
#   make static     fully static musl binary (needs the musl target)
#   make lint       cargo fmt --check + clippy
#   make clean

BIN        := sshtui
LOCAL_BIN  := $(HOME)/.local/bin
MUSL_TARGET := x86_64-unknown-linux-musl

.PHONY: build
build:
	cargo build --release

.PHONY: run
run:
	cargo run

.PHONY: test
test:
	cargo test

.PHONY: lint
lint:
	cargo fmt --check
	cargo clippy -- -D warnings

.PHONY: install
install:
	cargo install --path . --force

.PHONY: local
local: build
	mkdir -p $(LOCAL_BIN)
	ln -sf $(CURDIR)/target/release/$(BIN) $(LOCAL_BIN)/$(BIN)
	@echo "linked $(LOCAL_BIN)/$(BIN) -> target/release/$(BIN)"

.PHONY: static
static:
	rustup target add $(MUSL_TARGET) 2>/dev/null || true
	cargo build --release --target $(MUSL_TARGET)
	@echo "static binary: target/$(MUSL_TARGET)/release/$(BIN)"

.PHONY: clean
clean:
	cargo clean
