PREFIX ?= $(HOME)/.local

# The script and its data only. The locker is a cargo crate:
#   cargo install --path lock
install:
	install -Dm755 aerial $(PREFIX)/bin/aerial
	install -Dm644 videos.txt $(PREFIX)/share/aerial/videos.txt
	install -Dm644 apple-root-ca.pem $(PREFIX)/share/aerial/apple-root-ca.pem
	install -Dm644 input.conf $(PREFIX)/share/aerial/input.conf
	install -Dm644 aerial.lua $(PREFIX)/share/aerial/aerial.lua

uninstall:
	rm -f $(PREFIX)/bin/aerial
	rm -rf $(PREFIX)/share/aerial

.PHONY: install uninstall
