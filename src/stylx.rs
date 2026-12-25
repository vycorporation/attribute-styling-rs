// Audit model: ChatGPT (GPT-6.3 Astra, Max)
// Audit date: 2026-12-25

//! Inspect fixed RGB ramps in a bounded, read-only `SQLite` style database.
//! Report unsupported rows separately from failures that invalidate the whole catalog.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    marker::PhantomData,
    path::Path,
};

use rusqlite::{Connection, OpenFlags, Row, config::DbConfig, types::ValueRef};
use serde::{
    Deserialize,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use thiserror::Error;

use crate::{ColorRamp, Rgba};

/// Stable identity for the narrow read-only `.stylx` contract.
pub const STYLX_READER_IDENTITY: &str = "stylx_fixed_rgb_v1";

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
const MAX_DATABASE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RAMP_ITEMS: usize = 4096;
const MAX_ITEM_STRING_BYTES: usize = 4096;
const MAX_CONTENT_BYTES: usize = 1024 * 1024;
const MAX_STOPS: usize = 4096;
const CHANNEL_INTEGER_EPSILON: f64 = 1e-9;

const EXPECTED_ITEMS_COLUMNS: [(&str, &str, i64); 7] = [
    ("ID", "INTEGER", 1),
    ("CLASS", "INTEGER", 0),
    ("CATEGORY", "TEXT", 0),
    ("NAME", "TEXT", 0),
    ("TAGS", "TEXT", 0),
    ("CONTENT", "TEXT", 0),
    ("KEY", "TEXT", 0),
];

/// One supported fixed RGB ramp extracted from a caller-provided style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StylxRamp {
    name: String,
    key: String,
    category: String,
    colors: Vec<Rgba>,
}

impl StylxRamp {
    /// Returns the display name stored by the style.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the stable item key stored by the style.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Returns the style category.
    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    /// Returns the exact ordered fixed colors.
    #[must_use]
    pub fn colors(&self) -> &[Rgba] {
        &self.colors
    }

    /// Creates an ordinary crate-owned fixed ramp.
    #[must_use]
    pub fn color_ramp(&self, reversed: bool) -> ColorRamp {
        ColorRamp::Fixed {
            colors: self.colors.clone(),
            reversed,
        }
    }
}

/// Why a color-ramp row was not imported.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum StylxUnsupportedReason {
    /// The CIM ramp kind is outside the fixed-ramp subset.
    #[error("unsupported CIM ramp type: {0}")]
    UnsupportedRampType(String),
    /// The fixed-ramp arrangement is not the default ordered arrangement.
    #[error("unsupported fixed-ramp arrangement: {0}")]
    UnsupportedArrangement(String),
    /// A color uses a non-RGB CIM color model.
    #[error("unsupported CIM color type: {0}")]
    UnsupportedColorType(String),
    /// A ramp or color names an external or non-default color profile.
    #[error("unsupported profile-dependent color space")]
    UnsupportedColorSpace,
    /// A channel cannot be represented exactly by the crate RGBA contract.
    #[error("color channel cannot be represented exactly as eight-bit RGBA")]
    InvalidColorChannel,
    /// The fixed ramp contains no colors.
    #[error("fixed ramp contains no colors")]
    EmptyFixedRamp,
    /// The fixed ramp exceeds the bounded stop count.
    #[error("fixed ramp contains {observed} colors; maximum is {maximum}")]
    TooManyStops {
        /// Observed stop count.
        observed: usize,
        /// Maximum supported stop count.
        maximum: usize,
    },
    /// The `CONTENT` value is not `SQLite` text.
    #[error("CONTENT is binary or otherwise not SQLite text")]
    NonTextContent,
    /// Required item fields are absent, non-text, or empty.
    #[error("required item fields are missing, non-text, or empty")]
    MalformedItem,
    /// The CIM JSON is malformed or contains fields outside the supported subset.
    #[error("unsupported or malformed CIM JSON: {0}")]
    MalformedCim(String),
}

/// One color-ramp row rejected without aborting catalog inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StylxUnsupportedEntry {
    name: Option<String>,
    key: Option<String>,
    reason: StylxUnsupportedReason,
}

impl StylxUnsupportedEntry {
    /// Returns the display name when it was a valid bounded string.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the item key when it was a valid bounded string.
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// Returns the typed incompatibility reason.
    #[must_use]
    pub const fn reason(&self) -> &StylxUnsupportedReason {
        &self.reason
    }
}

/// Deterministically ordered supported and rejected color-ramp entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StylxCatalog {
    ramps: Vec<StylxRamp>,
    unsupported_entries: Vec<StylxUnsupportedEntry>,
}

impl StylxCatalog {
    /// Returns supported ramps in ascending `ITEMS.ID` order.
    #[must_use]
    pub fn ramps(&self) -> &[StylxRamp] {
        &self.ramps
    }

    /// Returns rejected color-ramp rows in ascending `ITEMS.ID` order.
    #[must_use]
    pub fn unsupported_entries(&self) -> &[StylxUnsupportedEntry] {
        &self.unsupported_entries
    }
}

/// Fatal failures that prevent safe style inspection.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum StylxError {
    /// The input is missing, unreadable, or not a regular file.
    #[error("cannot read .stylx input: {0}")]
    Input(String),
    /// The input exceeds the complete database byte limit.
    #[error(".stylx database is {observed} bytes; maximum is {maximum}")]
    DatabaseTooLarge {
        /// Observed file byte length.
        observed: u64,
        /// Maximum accepted file byte length.
        maximum: u64,
    },
    /// The input is not an ordinary rollback-journal `SQLite` 3 database.
    #[error("unsupported .stylx SQLite header or journal mode")]
    UnsupportedDatabaseEncoding,
    /// The `ITEMS` table does not exactly match the supported field shape.
    #[error("unsupported .stylx ITEMS table shape")]
    IncompatibleItemsSchema,
    /// `SQLite` could not inspect the bounded read-only database.
    #[error("cannot inspect .stylx database: {0}")]
    Database(String),
    /// The style contains more color-ramp rows than the bounded contract.
    #[error(".stylx contains {observed} ramp rows; maximum is {maximum}")]
    TooManyRampItems {
        /// Observed color-ramp row count.
        observed: usize,
        /// Maximum accepted color-ramp row count.
        maximum: usize,
    },
    /// A stored field exceeds its byte limit.
    #[error(".stylx row {row_id} field {field} is {observed} bytes; maximum is {maximum}")]
    ItemFieldTooLarge {
        /// Stable `SQLite` row identity.
        row_id: i64,
        /// Supported field name.
        field: &'static str,
        /// Observed byte length.
        observed: usize,
        /// Maximum accepted byte length.
        maximum: usize,
    },
    /// Two supported ramps have the same name or key.
    #[error("duplicate supported .stylx ramp {field}: {value}")]
    DuplicateRampIdentity {
        /// Conflicting identity field.
        field: &'static str,
        /// Repeated value.
        value: String,
    },
}

// Serde also accepts positional arrays for derived structs. CIM requires named
// object members. Feed the original map to the derive so duplicate keys remain
// visible instead of overwriting one another in an intermediate JSON value.
struct CimObject<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for CimObject<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = CimObject<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a CIM object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(CimObject)
            }
        }
        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

#[derive(Deserialize)]
struct CimRampType {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CimFixedColorRamp {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "colorSpace", default, deserialize_with = "present_value")]
    color_space: Option<CimObject<CimDefaultRgbColorSpace>>,
    colors: Vec<CimObject<CimRgbColor>>,
    #[serde(default, deserialize_with = "present_value")]
    arrangement: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CimRgbColor {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "colorSpace", default, deserialize_with = "present_value")]
    color_space: Option<CimObject<CimDefaultRgbColorSpace>>,
    values: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CimDefaultRgbColorSpace {
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

// Optional CIM fields may be omitted, but an explicit null is not a CIM value.
fn present_value<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Reads the supported fixed RGB ramp subset from a caller-provided `.stylx`.
///
/// Supply a stable local file. The reader checks its size and rollback-journal
/// header before opening it read-only. The schema, limits and catalog are read
/// in one `SQLite` transaction using fixed queries.
///
/// # Errors
///
/// Returns a typed fatal error when the input or table is incompatible, a
/// database or item resource bound is exceeded, `SQLite` inspection fails, or
/// supported ramps have ambiguous duplicate identities. Unsupported CIM ramp
/// entries are retained in [`StylxCatalog::unsupported_entries`] instead.
pub fn read_stylx(path: impl AsRef<Path>) -> Result<StylxCatalog, StylxError> {
    let path = path.as_ref();
    validate_file(path)?;
    // Resolve directory aliases (including macOS /tmp) without following a
    // replacement symlink at the final component when SQLite opens the file.
    let path = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => parent
            .canonicalize()
            .map_err(|error| StylxError::Input(error.to_string()))?
            .join(name),
        _ => path.to_path_buf(),
    };
    let mut connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(database_error)?;
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .map_err(database_error)?;
    let snapshot = connection.transaction().map_err(database_error)?;
    validate_items_schema(&snapshot)?;
    validate_resource_bounds(&snapshot)?;
    read_catalog(&snapshot)
}

fn validate_file(path: &Path) -> Result<(), StylxError> {
    let symlink_metadata = fs::symlink_metadata(path)
        .map_err(|error| StylxError::Input(format!("{}: {error}", path.display())))?;
    if symlink_metadata.file_type().is_symlink() || !symlink_metadata.is_file() {
        return Err(StylxError::Input(format!(
            "{} is not a regular non-symlink file",
            path.display()
        )));
    }
    if symlink_metadata.len() > MAX_DATABASE_BYTES {
        return Err(StylxError::DatabaseTooLarge {
            observed: symlink_metadata.len(),
            maximum: MAX_DATABASE_BYTES,
        });
    }
    let mut header = [0_u8; 20];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|error| StylxError::Input(format!("{}: {error}", path.display())))?;
    if &header[..16] != SQLITE_HEADER || header[18] != 1 || header[19] != 1 {
        return Err(StylxError::UnsupportedDatabaseEncoding);
    }
    Ok(())
}

fn validate_items_schema(connection: &Connection) -> Result<(), StylxError> {
    let mut statement = connection
        .prepare("PRAGMA table_xinfo('ITEMS')")
        .map_err(database_error)?;
    let columns = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    let expected = EXPECTED_ITEMS_COLUMNS
        .iter()
        .map(|(name, data_type, primary_key)| {
            ((*name).to_owned(), (*data_type).to_owned(), *primary_key, 0)
        })
        .collect::<Vec<_>>();
    if columns != expected {
        return Err(StylxError::IncompatibleItemsSchema);
    }
    Ok(())
}

fn validate_resource_bounds(connection: &Connection) -> Result<(), StylxError> {
    let count = connection
        .query_row("SELECT COUNT(*) FROM ITEMS WHERE CLASS = 2", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(database_error)?;
    let count = usize::try_from(count).map_err(|error| StylxError::Database(error.to_string()))?;
    if count > MAX_RAMP_ITEMS {
        return Err(StylxError::TooManyRampItems {
            observed: count,
            maximum: MAX_RAMP_ITEMS,
        });
    }

    let mut statement = connection
        .prepare(
            "SELECT ID, CATEGORY, NAME, TAGS, CONTENT, KEY
             FROM ITEMS WHERE CLASS = 2 ORDER BY ID",
        )
        .map_err(database_error)?;
    let mut rows = statement.query([]).map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let row_id = row.get::<_, i64>(0).map_err(database_error)?;
        for (index, field, maximum) in [
            (1, "CATEGORY", MAX_ITEM_STRING_BYTES),
            (2, "NAME", MAX_ITEM_STRING_BYTES),
            (3, "TAGS", MAX_ITEM_STRING_BYTES),
            (4, "CONTENT", MAX_CONTENT_BYTES),
            (5, "KEY", MAX_ITEM_STRING_BYTES),
        ] {
            // CAST(... AS BLOB) measures the database encoding. Inspect the
            // borrowed UTF-8 bytes that the catalog would actually copy.
            let observed = match row.get_ref(index).map_err(database_error)? {
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.len(),
                ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) => continue,
            };
            if observed > maximum {
                return Err(StylxError::ItemFieldTooLarge {
                    row_id,
                    field,
                    observed,
                    maximum,
                });
            }
        }
    }
    Ok(())
}

fn read_catalog(connection: &Connection) -> Result<StylxCatalog, StylxError> {
    let mut statement = connection
        .prepare(
            "SELECT CATEGORY, NAME, CONTENT, KEY
             FROM ITEMS WHERE CLASS = 2 ORDER BY ID",
        )
        .map_err(database_error)?;
    let mut rows = statement.query([]).map_err(database_error)?;
    let mut ramps = Vec::new();
    let mut unsupported_entries = Vec::new();
    let mut names = BTreeSet::new();
    let mut keys = BTreeSet::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let category = read_text(row, 0)?.filter(|value| !value.is_empty());
        let name = read_text(row, 1)?.filter(|value| !value.is_empty());
        let content = read_text(row, 2)?;
        let key = read_text(row, 3)?.filter(|value| !value.is_empty());
        let Some(content) = content else {
            unsupported_entries.push(unsupported(
                name,
                key,
                StylxUnsupportedReason::NonTextContent,
            ));
            continue;
        };
        let (name, key, category) = match (name, key, category) {
            (Some(name), Some(key), Some(category)) => (name, key, category),
            (name, key, _) => {
                unsupported_entries.push(unsupported(
                    name,
                    key,
                    StylxUnsupportedReason::MalformedItem,
                ));
                continue;
            }
        };
        match parse_fixed_ramp(&content) {
            Ok(colors) => {
                if !names.insert(name.clone()) {
                    return Err(StylxError::DuplicateRampIdentity {
                        field: "NAME",
                        value: name,
                    });
                }
                if !keys.insert(key.clone()) {
                    return Err(StylxError::DuplicateRampIdentity {
                        field: "KEY",
                        value: key,
                    });
                }
                ramps.push(StylxRamp {
                    name,
                    key,
                    category,
                    colors,
                });
            }
            Err(reason) => unsupported_entries.push(unsupported(Some(name), Some(key), reason)),
        }
    }
    Ok(StylxCatalog {
        ramps,
        unsupported_entries,
    })
}

fn parse_fixed_ramp(content: &str) -> Result<Vec<Rgba>, StylxUnsupportedReason> {
    let content = content.strip_suffix('\0').unwrap_or(content);
    if content.contains('\0') {
        return Err(StylxUnsupportedReason::MalformedCim(
            "embedded NUL in CIM JSON".to_owned(),
        ));
    }
    let CimObject(header) = serde_json::from_str::<CimObject<CimRampType>>(content)
        .map_err(|error| StylxUnsupportedReason::MalformedCim(error.to_string()))?;
    if header.kind != "CIMFixedColorRamp" {
        return Err(StylxUnsupportedReason::UnsupportedRampType(header.kind));
    }
    let ramp = decode_fixed_ramp(content)
        .map_err(|error| StylxUnsupportedReason::MalformedCim(error.to_string()))?;
    if ramp.kind != header.kind {
        return Err(StylxUnsupportedReason::MalformedCim(
            "inconsistent fixed ramp type".to_owned(),
        ));
    }
    validate_color_space(ramp.color_space.as_ref())?;
    if ramp
        .arrangement
        .as_deref()
        .is_some_and(|value| value != "Default")
    {
        return Err(StylxUnsupportedReason::UnsupportedArrangement(
            ramp.arrangement.unwrap_or_default(),
        ));
    }
    if ramp.colors.is_empty() {
        return Err(StylxUnsupportedReason::EmptyFixedRamp);
    }
    if ramp.colors.len() > MAX_STOPS {
        return Err(StylxUnsupportedReason::TooManyStops {
            observed: ramp.colors.len(),
            maximum: MAX_STOPS,
        });
    }
    ramp.colors.into_iter().map(convert_color).collect()
}

// The header pass has checked JSON syntax. The strict fixed-ramp schema admits
// numbers only in the ordered channel arrays. Parse them from their original
// text so the reader's float_roundtrip setting cannot change channel decisions.
fn decode_fixed_ramp(content: &str) -> Result<CimFixedColorRamp, serde_json::Error> {
    use serde::de::{Error, IgnoredAny};
    use std::borrow::Cow;

    let mut schema_input = Cow::Borrowed(content.as_bytes());
    let mut numbers = Vec::new();
    let mut json = content;
    let mismatch = || serde_json::Error::custom("unexpected CIM channel count");
    while let Some(start) = json.find(|ch| matches!(ch, '"' | '-' | '0'..='9')) {
        let rest = &json[start..];
        // Let the JSON reader find the entire token, including string escapes
        // and signed exponents. Only the original number text is converted.
        let mut scalar = serde_json::Deserializer::from_str(rest).into_iter::<IgnoredAny>();
        scalar.next().ok_or_else(mismatch)??;
        let (token, remaining) = rest.split_at(scalar.byte_offset());
        json = remaining;
        if token.starts_with('"') {
            continue;
        }
        let value = token.parse::<f64>().map_err(serde_json::Error::custom)?;
        // The default decoder can overflow on a finite value near f64::MAX.
        // Give only that number a same-width numeric placeholder for Serde's
        // type and duplicate checks. Keep the positions of later errors intact.
        if value.abs() > 255.0 && value.is_finite() && serde_json::from_str::<f64>(token).is_err() {
            let end = content.len() - remaining.len();
            let slot = &mut schema_input.to_mut()[end - token.len()..end];
            slot.fill(b' ');
            slot[0] = b'0';
        }
        numbers.push(value);
    }

    let mut ramp: CimFixedColorRamp = serde_json::from_slice(&schema_input)?;
    let mut channels = ramp
        .colors
        .iter_mut()
        .flat_map(|CimObject(c)| &mut c.values);
    for value in numbers {
        if !value.is_finite() {
            return Err(serde_json::Error::custom("number out of range"));
        }
        *channels.next().ok_or_else(mismatch)? = value;
    }
    if channels.next().is_some() {
        return Err(mismatch());
    }
    Ok(ramp)
}

fn convert_color(CimObject(color): CimObject<CimRgbColor>) -> Result<Rgba, StylxUnsupportedReason> {
    if color.kind != "CIMRGBColor" {
        return Err(StylxUnsupportedReason::UnsupportedColorType(color.kind));
    }
    validate_color_space(color.color_space.as_ref())?;
    if color.values.len() != 4 {
        return Err(StylxUnsupportedReason::MalformedCim(
            "CIMRGBColor values must contain exactly four channels".to_owned(),
        ));
    }
    let red = rgb_channel(color.values[0])?;
    let green = rgb_channel(color.values[1])?;
    let blue = rgb_channel(color.values[2])?;
    let alpha = alpha_channel(color.values[3])?;
    Ok(Rgba::new(red, green, blue, alpha))
}

fn validate_color_space(
    color_space: Option<&CimObject<CimDefaultRgbColorSpace>>,
) -> Result<(), StylxUnsupportedReason> {
    if color_space.is_none_or(|CimObject(color_space)| {
        color_space.kind == "CIMICCColorSpace" && color_space.url == "Default RGB"
    }) {
        Ok(())
    } else {
        Err(StylxUnsupportedReason::UnsupportedColorSpace)
    }
}

fn rgb_channel(value: f64) -> Result<u8, StylxUnsupportedReason> {
    exact_byte(value, 1.0)
}

fn alpha_channel(value: f64) -> Result<u8, StylxUnsupportedReason> {
    exact_byte(value, 255.0 / 100.0)
}

fn exact_byte(value: f64, scale: f64) -> Result<u8, StylxUnsupportedReason> {
    let scaled = value * scale;
    let rounded = scaled.round();
    if scaled.is_finite()
        && (0.0..=255.0).contains(&scaled)
        && (scaled - rounded).abs() <= CHANNEL_INTEGER_EPSILON
    {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Ok(rounded as u8)
    } else {
        Err(StylxUnsupportedReason::InvalidColorChannel)
    }
}

fn read_text(row: &Row<'_>, index: usize) -> Result<Option<String>, StylxError> {
    match row.get_ref(index).map_err(database_error)? {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(|value| Some(value.to_owned()))
            .map_err(|error| {
                StylxError::Database(format!("invalid UTF-8 in column {index}: {error}"))
            }),
        _ => Ok(None),
    }
}

fn unsupported(
    name: Option<String>,
    key: Option<String>,
    reason: StylxUnsupportedReason,
) -> StylxUnsupportedEntry {
    StylxUnsupportedEntry { name, key, reason }
}

#[allow(clippy::needless_pass_by_value)]
fn database_error(error: rusqlite::Error) -> StylxError {
    StylxError::Database(error.to_string())
}
