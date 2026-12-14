PREFIX ?= $(HOME)/.local

build:
	cargo build --release --manifest-path lock/Cargo.toml

install: build
	install -Dm755 aerial $(PREFIX)/bin/aerial
	install -Dm755 lock/target/release/aerial-lock $(PREFIX)/bin/aerial-lock
	install -Dm644 videos.txt $(PREFIX)/share/aerial/videos.txt
	install -Dm644 apple-root-ca.pem $(PREFIX)/share/aerial/apple-root-ca.pem
	install -Dm644 input.conf $(PREFIX)/share/aerial/input.conf
	install -Dm644 aerial.lua $(PREFIX)/share/aerial/aerial.lua

uninstall:
	rm -f $(PREFIX)/bin/aerial $(PREFIX)/bin/aerial-lock
	rm -rf $(PREFIX)/share/aerial

.PHONY: build install uninstall
