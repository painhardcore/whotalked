CARGO ?= cargo
MIN_RUST := 1.96

.DEFAULT_GOAL := help
.PHONY: help all doctor build install models test e2e lint uninstall

help: ## Show this list
	@awk -F ':.*## ' '/^[a-z0-9]+:.*## /{printf "  make %-10s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

all: install models ## Do everything: check tools, build, install, download the models

doctor: ## Check that this Mac has what the build needs
	@./scripts/doctor.sh $(CARGO) $(MIN_RUST)

build: doctor ## Build target/release/whotalked
	$(CARGO) build --release --locked

install: doctor ## Build and install the whotalked command into ~/.cargo/bin
	$(CARGO) install --path . --locked

models: build ## Download the models once, about 890 MB
	target/release/whotalked setup

test: ## Run the unit tests
	$(CARGO) test --release --locked

e2e: ## Run the end-to-end tests (needs the models and ffmpeg)
	$(CARGO) test --release --locked --test e2e -- --ignored --nocapture

lint: ## Check formatting and run clippy
	$(CARGO) fmt --check
	$(CARGO) clippy --release --locked --all-targets -- -D warnings

uninstall: ## Remove the command, keep saved transcripts, voices and models
	$(CARGO) uninstall whotalked
