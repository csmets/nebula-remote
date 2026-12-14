.PHONY: sync-nebula web build dev install-service uninstall-service

BIN := $(CURDIR)/target/release/nebula-remote
UNIT := $(HOME)/.config/systemd/user/nebula-remote.service

# Repin nebula-core to the installed nebula's release, after a `nebula upgrade`.
sync-nebula:
	@v=$$(nebula --version | awk '{print $$2}'); \
	sed -i "s|nebula\", tag = \"v[0-9.]*\"|nebula\", tag = \"v$$v\"|" Cargo.toml; \
	echo "nebula-core -> v$$v"; \
	cargo update -p nebula-core && cargo build

web:
	cd web && npm install --silent && npm run build

build: web
	cargo build --release

# Run in the foreground, for development.
dev: web
	cargo run -- serve

# Run at login as a systemd user service, with `nebula-remote` on PATH.
install-service: build
	mkdir -p $(dir $(UNIT)) $(HOME)/.local/bin
	ln -sf $(BIN) $(HOME)/.local/bin/nebula-remote
	ln -sf $(CURDIR)/scripts/nebula-say $(HOME)/.local/bin/nebula-say
	ln -sf $(CURDIR)/scripts/nebula-voice $(HOME)/.local/bin/nebula-voice
	sed "s|@BIN@|$(BIN)|" nebula-remote.service > $(UNIT)
	systemctl --user daemon-reload
	systemctl --user enable nebula-remote
	systemctl --user restart nebula-remote
	@echo "Running. Logs: journalctl --user -u nebula-remote -f"

uninstall-service:
	-systemctl --user disable --now nebula-remote
	rm -f $(UNIT) $(HOME)/.local/bin/nebula-remote $(HOME)/.local/bin/nebula-say $(HOME)/.local/bin/nebula-voice
	systemctl --user daemon-reload
