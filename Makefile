# PeltyMail — local helpers
# Linux / macOS / WSL / Git Bash:  make setup && make dev
# Windows PowerShell (no make):    .\make.ps1 setup; .\make.ps1 dev
#
# Requires: Rust (cargo), Node 22+, pnpm (corepack enable)

.PHONY: help setup env server web dev build docker clean

help:
	@echo ""
	@echo "  make setup    install web deps + create .env for local Vite"
	@echo "  make server   run Rust API on :8080 (auto-restarts on save)"
	@echo "  make web      run Vite on :5173 (proxies /api -> :8080)"
	@echo "  make dev      run API + web together"
	@echo "  make build    production web + release binary"
	@echo "  make docker   docker compose up --build"
	@echo "  make clean    remove web/dist and server target"
	@echo ""

setup: env
	cd web && pnpm install

env:
	@if [ ! -f .env ]; then \
		sed 's|^PELTYMAIL_PUBLIC_URL=.*|PELTYMAIL_PUBLIC_URL=http://localhost:5173|' .env.example > .env; \
		echo "Created .env (PELTYMAIL_PUBLIC_URL=http://localhost:5173)"; \
	else \
		echo ".env already exists"; \
	fi

# Rebuild + restart on Rust changes when cargo-watch is installed.
server:
	@cd server && if cargo --list | grep -qE '^\s+watch\b'; then \
		cargo watch -w src -w Cargo.toml -x run; \
	else \
		echo "Tip: 'cargo install cargo-watch' to auto-restart the server on changes."; \
		cargo run; \
	fi

# Use WEB_HOST=127.0.0.1 to keep Vite local on untrusted networks.
WEB_HOST ?= 0.0.0.0
web:
	cd web && pnpm dev --host $(WEB_HOST)

# Run both; Ctrl+C stops them. Needs GNU Make jobserver (-j).
dev:
	$(MAKE) -j2 server web

build:
	cd web && pnpm install && pnpm build
	cd server && cargo build --release

docker:
	docker compose up --build

clean:
	rm -rf web/dist server/target
