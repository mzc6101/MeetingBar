.PHONY: build test lint install clean

build:
	cargo build --workspace

test:
	cargo test --workspace

lint:
	cargo clippy --workspace --all-targets -- -D warnings

# Build MeetingBar.app and install it as the only copy in /Applications.
install:
	scripts/install.sh

clean:
	cargo clean
