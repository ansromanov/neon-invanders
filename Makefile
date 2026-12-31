.PHONY: run build web serve check

# Play the native version
run:
	cargo run --release

# Native binary: target/release/neon-invaders
build:
	cargo build --release

# Browser version: dist/ is a static site.
# Needs: rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli
web:
	cargo build --release --target wasm32-unknown-unknown
	wasm-bindgen --target web --no-typescript --out-dir dist target/wasm32-unknown-unknown/release/neon-invaders.wasm
	cp web/index.html dist/

# Browser version on http://localhost:8000
serve: web
	python3 -m http.server 8000 --bind 127.0.0.1 --directory dist

# Everything that CI checks
check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test
