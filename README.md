<!-- Audit model: ChatGPT (GPT-6.3 Astra, Max) -->
<!-- Audit date: 2026-12-25 -->

# attribute-styling

`attribute-styling` is a renderer-neutral Rust library for filtering typed
attributes, classifying values, sampling color ramps, and resolving immutable
visual style plans.

The Cargo package is `attribute-styling`; Rust code imports it as
`attribute_styling`.

## Why a separate crate?

[`vectorizer-rs`](https://github.com/vycorporation/vectorizer-rs), the
[`vycorporation/rerun`](https://github.com/vycorporation/rerun) graph
workbench, rendering CLIs, and future tools need the same GIS-style
classification semantics. This repository makes those rules reusable without
making any renderer, storage engine, or GUI authoritative.

The public interface contains crate-owned types. It does not expose Arrow,
Parquet, DataFusion, Rerun, image, wgpu, or vectorizer-specific types.

## Current capabilities

The first functional release provides:

- dependency-neutral feature records and typed scalar attributes;
- null, comparison, membership, and Boolean-composition filters;
- single, categorical, equal-interval, quantile/equal-count, pretty,
  Jenks natural breaks, population-standard-deviation, manual-break, and continuous classification;
- a crate-owned RGBA contract, all 48 supported named `colorous` presets,
  custom stops, and reversal;
- deterministic class boundaries, assignments, colors, filter outcomes, and
  legends; and
- explicit null, tie, boundary, degenerate-input, and requested/effective class
  semantics.

Jenks uses every observation (weighted ties), not a sampled approximation.
Standard-deviation classes use population sigma and mean-centered cuts.
See [statistical classifier contracts](docs/classification.md#statistical-classifiers) for boundaries, numerical and resource limits.

The optional `stylx` feature adds a narrow read-only adapter for
caller-provided ArcGIS Pro style databases. It imports only fixed ramps made
from losslessly representable RGB colors; see
[`docs/stylx.md`](docs/stylx.md) for the exact compatibility and security
contract.

`vectorizer-rs` uses this crate in its `render` subcommand to style existing
curve output and write separate caller-selected artifacts. It retains ownership
of canonical `preview.png`, cubic outputs, and their artifact contracts; see its
[current rendering contract](https://github.com/vycorporation/vectorizer-rs/blob/main/docs/attribute-rendering.md).

## GIS styling references

Use these projects as primary design and comparison references, not automatic dependencies, numerical authorities, or limits on palette coverage:

- [RustGIS](https://github.com/opengeos/RustGIS), especially its
  [cartography guide](https://github.com/opengeos/RustGIS/blob/main/docs/user-guide/cartography.md),
  for classification methods, manual breaks, color ramps, and legend semantics.
- [GeoLibre](https://github.com/opengeos/GeoLibre), especially its
  [styling guide](https://github.com/opengeos/GeoLibre/blob/main/docs/user-guide/styling.md),
  for graduated/categorical/rule-based styling, class controls, normalization,
  and how those choices are explained in the UI and legends.

Classification, ramps, filters, and immutable style-plan semantics belong here;
consumers such as `aries-render-rs` should reuse them rather than implement
another classifier. Rendering, export, and GUI controls remain consumer-owned.
Evaluate new methods against independent fixtures covering nulls, ties, boundaries,
degenerate inputs, and requested versus effective class counts before adoption.
These references do not imply implemented feature parity.

RustGIS's repository code is Apache-2.0 and GeoLibre's is MIT; palette data and
other bundled assets can have separate notices. Check the exact source and asset
licenses before copying code or palettes. This reference adds no dependency.

### What to borrow, and what to validate

Use RustGIS as a reference for classifier and ramp-interchange breadth, and
GeoLibre for clear consumer controls: attribute, method, class count, and ramp,
with a preview before applying. A legend should state the method actually used;
editing computed breaks should produce an explicit manual-break plan, not keep
the old automatic-method label.

Jenks and standard-deviation classification are implemented with explicit crate-owned contracts.
Do not adopt reference algorithms by name alone:
RustGIS's Jenks code samples at most 1,000 values, and the two projects document
different geometric-interval behavior for nonpositive values. Pin and test
sampling, variance convention, boundaries, ties, and invalid-domain policies.
Keep these enhancements separate from existing renderer delivery acceptance.

## Example

```rust
use std::collections::BTreeMap;

use attribute_styling::{
    AttributeValue, Classification, Classifier, ColorRamp, FeatureRecord,
    StyleSpec, resolve_style,
};

let features = [1.0, 4.0, 9.0]
    .into_iter()
    .enumerate()
    .map(|(index, length)| {
        FeatureRecord::new(
            format!("curve-{index}"),
            BTreeMap::from([(
                "length".to_owned(),
                AttributeValue::try_f64(length)?,
            )]),
        )
    })
    .collect::<Result<Vec<_>, _>>()?;

let plan = resolve_style(
    &features,
    &StyleSpec {
        filter: None,
        classification: Classification::Numeric {
            attribute: "length".to_owned(),
            classifier: Classifier::Quantile { classes: 3 },
        },
        ramp: ColorRamp::Viridis { reversed: false },
    },
)?;

assert_eq!(plan.effective_class_count(), 3);

# Ok::<(), attribute_styling::StylingError>(())
```

See [`docs/classification.md`](docs/classification.md) for exact boundaries,
ties, nulls, ramp catalog semantics, and determinism.
The first independent real-artifact check is recorded in
[`docs/validation/2026-07-25-vectorizer-qgis.md`](docs/validation/2026-07-25-vectorizer-qgis.md).

## Review status

The [latest audit and its scope](AGENTS.md#latest-audit) are recorded in
the repository guidance. See the [changelog](CHANGELOG.md) for the
release and compatibility history.

The crate version is declared in `Cargo.toml`. Compatible fixes increment the
patch version; breaking public API changes increment the minor version while
the crate remains below 1.0. Each version's changes are recorded in the
changelog. A repository version does not imply publication to crates.io.

## Validation

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
git diff --check
```

Run `cargo test --no-default-features` to exercise the core without the SQLite adapter.
Use `cargo tree --locked --no-default-features -e normal` to check its dependency boundary.
The optional [real style test](docs/stylx.md#external-validation) needs a separately supplied database.
For transported plans, enable `serde_json/float_roundtrip` when reading JSON so adjacent bounds and sampled colors survive decoding.

Ordinary development and release validation use the exact Rust 1.97.1
toolchain declared in `rust-toolchain.toml`.
The minimum supported Rust version for this crate is 1.92.
Consumer workspaces may require a newer compiler.
The crate uses Rust 2024, forbids unsafe Rust, and is licensed under either
Apache-2.0 or MIT.

### Normalized continuous domains

For continuous colors with explicit bounds, percentile trimming, sample-standard-
deviation ranges or positive logarithmic scaling, use
`Classification::ContinuousNormalized`. The resolved plan retains validated
numeric-domain and ramp metadata for consumer-owned gradient legends. Existing
continuous/discrete requests are unchanged. See the
[normalization contract](docs/design/numeric-normalization.md); renderer/CLI
integration and end-to-end Java comparison are separate consumer work.

See [palette coverage and licensing](docs/dependencies.md#gis-reference-and-palette-policy) for how these references inform future additions without restricting the catalog.
