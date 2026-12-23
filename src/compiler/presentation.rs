//! Deterministic catalog, SmartView, and shelf bundles.

use crate::OperatorError;
use crate::crds::{
    CatalogDefinitionSpec, ShelfPlacementLayoutSpec, ShelfPolicySpec, SmartViewDefinition,
    SuyoriCatalog, SuyoriShelfLayout, SuyoriSmartView,
};
use crate::schema::{SchemaKind, validate_json_value, validate_yaml_document};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Serialize)]
struct CompiledCatalogBundle<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    catalogs: Vec<&'a CatalogDefinitionSpec>,
}

#[derive(Debug, Serialize)]
struct CompiledSmartViewBundle<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    views: Vec<&'a SmartViewDefinition>,
}

#[derive(Debug, Serialize)]
struct CompiledShelfBundle<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    policy: ShelfPolicySpec,
    layouts: Vec<&'a ShelfPlacementLayoutSpec>,
}

pub(super) fn compile_catalogs(
    catalogs: &[&SuyoriCatalog],
) -> Result<Option<String>, OperatorError> {
    if catalogs.is_empty() {
        return Ok(None);
    }

    let mut defs = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut duplicates = Vec::new();

    for catalog_crd in catalogs {
        for def in &catalog_crd.spec.catalogs {
            if !seen_ids.insert(def.id.as_str()) {
                duplicates.push(format!(
                    "semantic: duplicate catalog id at catalogs[{}]",
                    defs.len()
                ));
            }
            defs.push(def);
        }
    }

    if !duplicates.is_empty() {
        duplicates.sort();
        return Err(OperatorError::HaTopologyViolation {
            violations: duplicates,
        });
    }

    let bundle = CompiledCatalogBundle {
        api_version: "suyori.io/v1",
        kind: "CatalogBundle",
        catalogs: defs,
    };

    let json_value = serde_json::to_value(&bundle)?;
    validate_json_value(SchemaKind::CatalogBundle, &json_value)?;

    let yaml = serde_norway::to_string(&bundle)?;
    validate_yaml_document(SchemaKind::CatalogBundle, &yaml)?;
    Ok(Some(yaml))
}

pub(super) fn compile_smart_views(
    smart_views: &[&SuyoriSmartView],
) -> Result<Option<String>, OperatorError> {
    if smart_views.is_empty() {
        return Ok(None);
    }

    let mut views = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut duplicates = Vec::new();

    for sv in smart_views {
        for view in &sv.spec.views {
            if !seen_ids.insert(view.id.as_str()) {
                duplicates.push(format!(
                    "semantic: duplicate smart view id at views[{}]",
                    views.len()
                ));
            }
            views.push(view);
        }
    }

    if !duplicates.is_empty() {
        duplicates.sort();
        return Err(OperatorError::HaTopologyViolation {
            violations: duplicates,
        });
    }

    let bundle = CompiledSmartViewBundle {
        api_version: "suyori.io/v1",
        kind: "SmartViewBundle",
        views,
    };

    let json_value = serde_json::to_value(&bundle)?;
    validate_json_value(SchemaKind::SmartViewBundle, &json_value)?;

    let yaml = serde_norway::to_string(&bundle)?;
    validate_yaml_document(SchemaKind::SmartViewBundle, &yaml)?;
    Ok(Some(yaml))
}

pub(super) fn compile_shelf_layouts(
    shelf_layouts: &[&SuyoriShelfLayout],
) -> Result<Option<String>, OperatorError> {
    if shelf_layouts.is_empty() {
        return Ok(None);
    }

    let allow_profile_overrides = shelf_layouts
        .iter()
        .all(|sl| sl.spec.policy.allow_profile_overrides);
    let mut locked_ids = BTreeSet::new();
    let mut layouts = Vec::new();
    let mut seen_placements = BTreeSet::new();
    let mut violations = Vec::new();

    for sl in shelf_layouts {
        for locked in &sl.spec.policy.locked_shelf_ids {
            locked_ids.insert(locked.clone());
        }
        for layout in &sl.spec.layouts {
            if !seen_placements.insert(layout.placement) {
                violations.push(format!(
                    "semantic: duplicate shelf layout placement at layouts[{}]",
                    layouts.len()
                ));
            }
            let mut seen_shelves = BTreeSet::new();
            for (index, shelf) in layout.shelves.iter().enumerate() {
                if !seen_shelves.insert(shelf.id.as_str()) {
                    violations.push(format!(
                        "semantic: duplicate shelf id at layouts[{}].shelves[{index}]",
                        layouts.len()
                    ));
                }
            }
            layouts.push(layout);
        }
    }

    if !violations.is_empty() {
        violations.sort();
        return Err(OperatorError::HaTopologyViolation { violations });
    }

    let bundle = CompiledShelfBundle {
        api_version: "suyori.io/v1",
        kind: "ShelfBundle",
        policy: ShelfPolicySpec {
            allow_profile_overrides,
            locked_shelf_ids: locked_ids.into_iter().collect(),
        },
        layouts,
    };

    let json_value = serde_json::to_value(&bundle)?;
    validate_json_value(SchemaKind::ShelfBundle, &json_value)?;

    let yaml = serde_norway::to_string(&bundle)?;
    validate_yaml_document(SchemaKind::ShelfBundle, &yaml)?;
    Ok(Some(yaml))
}
