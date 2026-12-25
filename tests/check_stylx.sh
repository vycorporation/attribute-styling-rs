#!/bin/sh
# Audit model: ChatGPT (GPT-6.3 Astra, Max)
# Audit date: 2026-12-25
# Run the file adapter tests with only the features a normal dependency enables.
# The library's own plan transport tests opt in to exact JSON float decoding.
set -eu

cd "$(dirname "$0")/.."
cargo fetch --locked
work=$(mktemp -d "${TMPDIR:-/tmp}/stylx-test.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
ln -s "$PWD" "$work/library"
cp Cargo.lock "$work/"
cat > "$work/Cargo.toml" <<'TOML'
[workspace]

[package]
name = "stylx-contract"
version = "0.0.0"
edition = "2024"
publish = false

[features]
stylx = ["attribute-styling/stylx", "dep:rusqlite"]

[dependencies]
attribute-styling = { path = "library", optional = true }
rusqlite = { version = "0.37", default-features = false, optional = true }
serde_json = "1"

[[test]]
name = "stylx_contract"
path = "library/tests/stylx_contract.rs"
TOML

# Resolve the extra local package from the locked cache, then freeze the graph.
manifest="$work/Cargo.toml"
json_features() {
    cargo tree --manifest-path "$manifest" --offline -e normal -i serde_json \
        --depth 0 --prefix none --format '{f}' "$@"
}
plain=$(json_features)
with_stylx=$(json_features --features stylx)
if [ "$plain" != "$with_stylx" ]; then
    echo "stylx changed serde_json features from $plain to $with_stylx" >&2
    exit 1
fi
cargo test --target-dir "$work/target" --manifest-path "$manifest" --frozen --features stylx --test stylx_contract "$@"
