<!-- Audit model: ChatGPT (GPT-6.3 Astra, Max) -->
<!-- Audit date: 2026-12-25 -->

# Read-only `.stylx` fixed RGB ramps

The optional `stylx_fixed_rgb_v1` adapter reads a narrow subset of an ArcGIS
Pro `.stylx` file into crate-owned fixed `ColorRamp` values. It is a format
adapter, not an ArcGIS renderer or compatibility claim.

## Source-informed storage boundary

ArcGIS Pro documents styles as individual databases with a `.stylx`
extension. An Esri support procedure shows the `ITEMS` fields and identifies
`CONTENT` as CIM JSON. The CIM API documents `CIMFixedColorRamp` as an ordered
color list.

- <https://pro.arcgis.com/en/pro-app/latest/help/projects/styles.htm>
- <https://support.esri.com/en-us/knowledge-base/how-to-import-svg-files-into-a-style-file-using-python--000038814>
- <https://pro.arcgis.com/en/pro-app/3.5/sdk/api-reference/topic1375.html>
- <https://developers.arcgis.com/javascript/latest/references/core/symbols/cim/types/>

Version 1 requires an ordinary rollback-journal SQLite 3 file and exactly this
table field shape:

```sql
CREATE TABLE ITEMS (
    ID INTEGER PRIMARY KEY,
    CLASS INTEGER,
    CATEGORY TEXT,
    NAME TEXT,
    TAGS TEXT,
    CONTENT TEXT,
    KEY TEXT
);
```

Additional or missing fields are incompatible. A unique index on `KEY` is
normal but is not relied upon; the reader independently rejects duplicate
supported names or keys. Only `CLASS = 2` color-ramp rows are inspected, in
ascending `ID` order.

`CONTENT` must be SQLite TEXT that yields one UTF-8 JSON object.
The reader accepts a single trailing NUL as a storage terminator, as observed in ArcGIS Pro files.
Embedded or repeated trailing NULs are malformed.
The reader reports binary or compressed blobs as unsupported without decoding them.
Invalid UTF-8 in SQLite TEXT fields used by the reader (`CATEGORY`, `NAME`,
`CONTENT`, or `KEY`) fails inspection with `StylxError::Database` rather than
panicking or replacing malformed bytes.

## Supported CIM subset

The root object must be `CIMFixedColorRamp`.
The ramp, its colors and optional profiles must be JSON objects with unique field names.
A repeated member or a positional array in place of one of these objects makes a fixed ramp malformed.
The `colors` array must contain at least one `CIMRGBColor` object and preserves source order.
The `arrangement` field may be absent or `"Default"`.

Each RGB color contains exactly four finite values:

```text
red, green, blue: 0 through 255
alpha:            0 through 100 percent
```

The RGB values must be within `1e-9` of an eight-bit integer. The alpha
percentage must map within `1e-9` of an exact eight-bit alpha. This accepts
observed floating serialization residue while rejecting a color that would
require lossy quantization. For example, alpha `80` maps exactly to `204`,
while alpha `50` would map to `127.5` and is rejected.

The adapter uses the original JSON number text to round each channel to binary64 before applying these checks.
In a well-formed RGB color, a finite channel outside the allowed range yields `InvalidColorChannel`, even when it rounds to `f64::MAX`.
A number that overflows binary64, a nonnumeric value or a channel count other than four yields `MalformedCim`.
The `stylx` feature requests only the default `serde_json` features, so other readers keep their chosen floating-point behavior.
For [serialized style plans](classification.md#serialized-plans), readers using `serde_json` must explicitly enable `float_roundtrip` to preserve adjacent bounds and sampled colors.

`colorSpace` may be absent or exactly
`{"type":"CIMICCColorSpace","url":"Default RGB"}`. Any other ICC URL or color
space is profile-dependent and unsupported.

The reader reports rather than approximates:

- continuous, multipart, algorithmic, random, or procedural ramp types;
- CMYK, HSV, HSL, LAB, ICC-profile-dependent, and other color models;
- non-default fixed-ramp arrangements;
- malformed, unknown-field, empty, binary, or compressed content;
- colors that cannot enter the crate's RGBA contract without quantization.

Recognized entries and typed unsupported entries are both returned so a
caller can build a complete inspection report.

## Read-only and resource contract

Supply a stable local file in a directory whose contents cannot be replaced during inspection.
The preliminary size and header checks and the SQLite open are distinct filesystem operations.
The reader rejects a symlink as the input file, non-regular files, files above 16 MiB, non-SQLite headers and WAL-mode headers.
It resolves directory aliases, requests a read-only, no-follow SQLite connection and disables trusted schema processing.
It checks the schema, row count, byte limits and catalog within one read transaction.
Text limits apply to the UTF-8 bytes SQLite returns, including any trailing terminator.
Binary fields are bounded by their raw byte length.
The reader never executes SQL from `CONTENT`, performs network access or writes the database.

The fixed limits are:

```text
database bytes       16,777,216
color-ramp rows           4,096
name/key/category/tag     4,096 UTF-8 bytes each
CONTENT bytes         1,048,576 per row
fixed colors              4,096 per ramp
```

The synthetic tests set the file read-only, attest its bytes before and after
inspection, and verify that no journal, WAL, or shared-memory sidecar appears.
They exercise size limits, malformed entries, duplicate names, encoding differences and schema changes.

The plan tests enable exact JSON float decoding as a development dependency.
Run `tests/check_stylx.sh` on a POSIX host to compare the normal JSON features with and without `stylx` and run the adapter tests without that development dependency.
To include the external test, set `STYLX_REAL_FIXTURE` to the absolute input path and run `tests/check_stylx.sh -- --include-ignored`.

## External validation

On 2026-07-25, the ignored real-file test was run against the public
`Scientific Colour Maps 8.0.1` ArcGIS Pro style (item
`db36aff062ec4218a9bd384b74dc6e9d`) without committing or redistributing it:

```text
file bytes: 6,258,688
sha256: 366431c67b309ad127415d30262c02ce17765da5683baa0d36e2416ef1d9c06a
supported fixed RGB ramps: 160
unsupported multipart ramps: 40
unsupported lossy-channel fixed ramps: 22
input bytes changed: no
SQLite sidecars created: no
```

The command was:

```bash
STYLX_REAL_FIXTURE=/tmp/scientific-colour-maps-8.stylx \
  cargo test --features stylx --test stylx_contract \
  inspects_external_validation_style_without_mutating_it -- \
  --ignored --exact
```

The caller remains responsible for rights to any style file. No Esri asset is
included in this repository.
