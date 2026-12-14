PREFIX ?= $(HOME)/.local

install:
	install -Dm755 aerial $(PREFIX)/bin/aerial
	install -Dm644 videos.txt $(PREFIX)/share/aerial/videos.txt
	install -Dm644 apple-root-ca.pem $(PREFIX)/share/aerial/apple-root-ca.pem

uninstall:
	rm -f $(PREFIX)/bin/aerial
	rm -rf $(PREFIX)/share/aerial

.PHONY: install uninstall
