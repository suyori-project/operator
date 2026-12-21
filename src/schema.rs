//! Embedded Suyori v1 Draft 2020-12 JSON Schema validators.
//!
//! Every declarative configuration YAML document compiled by the operator is validated
//! against the canonical schemas sourced from `suyori-project/contracts` (`MIT OR Apache-2.0`)
//! before any Kubernetes `ConfigMap` is applied.

use std::sync::OnceLock;

use jsonschema::Validator;
use serde_json::Value;

use crate::OperatorError;

/// Raw embedded `config.schema.json` (Suyori v1 `ServerConfig`).
pub const CONFIG_SCHEMA_JSON: &str = include_str!("../schemas/v1/config.schema.json");
/// Raw embedded `catalog-bundle.schema.json` (Suyori v1 `CatalogBundle`).
pub const CATALOG_BUNDLE_SCHEMA_JSON: &str =
    include_str!("../schemas/v1/catalog-bundle.schema.json");
/// Raw embedded `smart-view-bundle.schema.json` (Suyori v1 `SmartViewBundle`).
pub const SMART_VIEW_BUNDLE_SCHEMA_JSON: &str =
    include_str!("../schemas/v1/smart-view-bundle.schema.json");
/// Raw embedded `shelf-bundle.schema.json` (Suyori v1 `ShelfBundle`).
pub const SHELF_BUNDLE_SCHEMA_JSON: &str = include_str!("../schemas/v1/shelf-bundle.schema.json");

static CONFIG_VALIDATOR: OnceLock<Result<Validator, String>> = OnceLock::new();
static CATALOG_VALIDATOR: OnceLock<Result<Validator, String>> = OnceLock::new();
static SMART_VIEW_VALIDATOR: OnceLock<Result<Validator, String>> = OnceLock::new();
static SHELF_VALIDATOR: OnceLock<Result<Validator, String>> = OnceLock::new();

/// Canonical Suyori v1 declarative schema selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaKind {
    /// `ServerConfig` (`config.schema.json`).
    ServerConfig,
    /// `CatalogBundle` (`catalog-bundle.schema.json`).
    CatalogBundle,
    /// `SmartViewBundle` (`smart-view-bundle.schema.json`).
    SmartViewBundle,
    /// `ShelfBundle` (`shelf-bundle.schema.json`).
    ShelfBundle,
}

impl SchemaKind {
    /// Return the embedded schema file name.
    #[must_use]
    pub const fn schema_file_name(self) -> &'static str {
        match self {
            Self::ServerConfig => "config.schema.json",
            Self::CatalogBundle => "catalog-bundle.schema.json",
            Self::SmartViewBundle => "smart-view-bundle.schema.json",
            Self::ShelfBundle => "shelf-bundle.schema.json",
        }
    }

    /// Return the logical ConfigMap document name associated with this schema.
    #[must_use]
    pub const fn document_name(self) -> &'static str {
        match self {
            Self::ServerConfig => "config.yaml",
            Self::CatalogBundle => "catalogs.yaml",
            Self::SmartViewBundle => "smart-views.yaml",
            Self::ShelfBundle => "shelves.yaml",
        }
    }

    /// Return the raw embedded JSON Schema source text.
    #[must_use]
    pub const fn raw_schema(self) -> &'static str {
        match self {
            Self::ServerConfig => CONFIG_SCHEMA_JSON,
            Self::CatalogBundle => CATALOG_BUNDLE_SCHEMA_JSON,
            Self::SmartViewBundle => SMART_VIEW_BUNDLE_SCHEMA_JSON,
            Self::ShelfBundle => SHELF_BUNDLE_SCHEMA_JSON,
        }
    }

    fn validator(self) -> Result<&'static Validator, OperatorError> {
        let cell = match self {
            Self::ServerConfig => &CONFIG_VALIDATOR,
            Self::CatalogBundle => &CATALOG_VALIDATOR,
            Self::SmartViewBundle => &SMART_VIEW_VALIDATOR,
            Self::ShelfBundle => &SHELF_VALIDATOR,
        };
        let compiled = cell.get_or_init(|| compile_validator(self.raw_schema()));
        match compiled {
            Ok(validator) => Ok(validator),
            Err(message) => Err(OperatorError::SchemaCompile {
                schema: self.schema_file_name(),
                message: message.clone(),
            }),
        }
    }
}

fn compile_validator(schema_raw: &str) -> Result<Validator, String> {
    let schema_value: Value = serde_json::from_str(schema_raw).map_err(|err| err.to_string())?;
    jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(&schema_value)
        .map_err(|err| err.to_string())
}

/// Validate a parsed JSON value against the specified embedded Draft 2020-12 Suyori v1 schema.
pub fn validate_json_value(kind: SchemaKind, value: &Value) -> Result<(), OperatorError> {
    let validator = kind.validator()?;
    let mut errors: Vec<String> = validator
        .iter_errors(value)
        // Instance paths can contain user-defined map keys and validator
        // messages can quote entire values. Follow references in the schema
        // so shared rules still identify the field that uses them.
        .map(|err| format!("violated schema rule {}", err.evaluation_path()))
        .collect();
    if errors.is_empty() {
        return Ok(());
    }
    errors.sort();
    errors.dedup();
    Err(OperatorError::SchemaValidationFailed {
        document: kind.document_name(),
        errors,
    })
}

/// Parse a YAML document and validate it against the specified embedded Draft 2020-12 schema.
pub fn validate_yaml_document(kind: SchemaKind, yaml: &str) -> Result<(), OperatorError> {
    let value: Value = serde_norway::from_str(yaml).map_err(|err| {
        // The parser's path also contains keys from the submitted document.
        let document = kind.document_name();
        let message = match err.location() {
            Some(loc) => format!(
                "invalid {document} at line {}, column {}",
                loc.line(),
                loc.column()
            ),
            None => format!("invalid {document}"),
        };
        OperatorError::Yaml(serde::de::Error::custom(message))
    })?;
    validate_json_value(kind, &value)
}
