# image-check — common dev + release tasks.
#
#   make check                     # what CI runs: fmt-check + clippy + tests
#   make release VERSION=v0.2.0     # verify, bump, tag, push, move the major tag

.DEFAULT_GOAL := help
.PHONY: help build test e2e fmt fmt-check lint check run clean release

BIN := image-check

help: ## Show this help
	@grep -hE '^[a-z0-9-]+:.*?## ' $(MAKEFILE_LIST) \
		| awk 'BEGIN{FS=":.*?## "}{printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}'

build: ## Build the release binary
	cargo build --release

test: ## Run the offline unit tests
	cargo test

e2e: ## Run the live e2e tests (hits real registries)
	cargo test -- --ignored

fmt: ## Format the code
	cargo fmt --all

fmt-check: ## Check formatting without writing
	cargo fmt --all --check

lint: ## Run clippy as a hard gate
	cargo clippy --all-targets -- -D warnings

check: fmt-check lint test ## Run the full CI gate locally

run: ## Run against a path: make run ARGS="./manifests --markdown"
	cargo run --release -- $(ARGS)

clean: ## Remove build artifacts
	cargo clean

# --- Release -----------------------------------------------------------------
# Bumps Cargo.toml + action.yml's IC_VERSION to VERSION, commits if anything
# changed, tags, pushes, and force-moves the floating major tag (e.g. v1) so
# `uses: owner/repo@v1` resolves to this release. release.yml then builds and
# uploads the binaries that action.yml downloads.
release: ## Cut a release: make release VERSION=vX.Y.Z
	@test -n "$(VERSION)" || { echo "usage: make release VERSION=vX.Y.Z"; exit 1; }
	@echo "$(VERSION)" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+$$' \
		|| { echo "error: VERSION must look like vX.Y.Z (got '$(VERSION)')"; exit 1; }
	@test -z "$$(git status --porcelain)" \
		|| { echo "error: working tree not clean; commit or stash first"; exit 1; }
	$(MAKE) check
	sed -i 's/^version = ".*"/version = "$(VERSION:v%=%)"/' Cargo.toml
	sed -i 's/^\( *IC_VERSION:\).*/\1 $(VERSION)/' action.yml
	cargo build --release            # refresh Cargo.lock with the new version
	@git add Cargo.toml action.yml Cargo.lock
	@git diff --cached --quiet \
		&& echo "version already $(VERSION); tagging existing commit" \
		|| git commit -m "Release $(VERSION)"
	git tag -a $(VERSION) -m "$(VERSION)"
	git push origin HEAD
	git push origin $(VERSION)
	@major=$$(echo "$(VERSION)" | sed -E 's/^(v[0-9]+).*/\1/'); \
		echo "moving floating tag $$major -> $(VERSION)"; \
		git tag -f $$major $(VERSION); \
		git push -f origin $$major
	@echo "released $(VERSION). Watch the build: gh run watch"
