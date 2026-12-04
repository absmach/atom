//! Compatibility, schema, guardrail, and secret-reference validation for `AppSpec v1`.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use uuid::Uuid;

use crate::{
    config::Config, error::AppError, models::enums::ObjectKind, schema::validate_json_schema,
};

use super::model::{
    AppScopeSpec, AppSpecV1, PlanAction, PlanDiffItem, ScopeMode, SecretRefKind,
    APPSPEC_SCHEMA_VERSION, KERNEL_VERSION, OBJECT_COORDINATION_VERSION,
};

pub const SUPPORTED_CAPABILITIES: &[&str] = &[
    "resource_profiles",
    "collection_authz",
    "object_coordination",
    "custom_endpoints",
    "files",
    "object_groups",
    "rbac_abac",
];

const RAW_SECRET_PREFIXES: &[&str] = &[
    "atom_",
    "atom_shared_",
    "-----BEGIN",
    "sk_",
    "sk-",
    "pk_live_",
    "pk_test_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "AIza",
    "AKIA",
];

const MAX_INCOMPATIBLE_SAMPLES: usize = 10;

pub fn parse_spec(raw: &Value) -> Result<AppSpecV1, AppError> {
    if !raw.is_object() {
        return Err(AppError::bad_request("appspec must be a JSON object"));
    }
    serde_json::from_value::<AppSpecV1>(raw.clone())
        .map_err(|err| AppError::bad_request(format!("invalid AppSpec v1 payload: {err}")))
}

fn blocked(
    resource_kind: &str,
    key: impl Into<String>,
    path: impl Into<String>,
    summary: impl Into<String>,
    reason: impl Into<String>,
) -> PlanDiffItem {
    PlanDiffItem {
        action: PlanAction::BlockedIncompatible,
        resource_kind: resource_kind.to_string(),
        key: key.into(),
        target_id: None,
        path: Some(path.into()),
        summary: summary.into(),
        reason: Some(reason.into()),
        affected_count: None,
        sample_ids: Vec::new(),
    }
}

pub fn is_valid_app_key_slug(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    let first = bytes[0];
    let last = bytes[bytes.len() - 1];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    if !(last.is_ascii_lowercase() || last.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub fn is_valid_env_var_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    if !(2..=64).contains(&bytes.len()) {
        return false;
    }
    bytes[0].is_ascii_uppercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

fn contains_raw_secret(value: &str) -> Option<&'static str> {
    if value.contains("-----BEGIN") {
        return Some("-----BEGIN");
    }
    for token in
        value.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '='))
    {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        for prefix in RAW_SECRET_PREFIXES {
            if trimmed.starts_with(prefix) {
                return Some(*prefix);
            }
        }
    }
    None
}

/// Validates an `AppSpecV1` structurally and against server `Config`.
/// Returns a list of `PlanDiffItem` entries (`PlanAction::BlockedIncompatible`)
/// for every detected incompatibility. An empty vector means valid.
pub fn validate_spec(spec: &AppSpecV1, config: &Config) -> Vec<PlanDiffItem> {
    let mut items = Vec::new();

    if spec.schema_version != APPSPEC_SCHEMA_VERSION {
        items.push(blocked(
            "appspec",
            spec.app.key.clone(),
            "$.schema_version",
            "unsupported AppSpec schema_version",
            format!(
                "expected schema_version {APPSPEC_SCHEMA_VERSION}, got {}",
                spec.schema_version
            ),
        ));
    }

    if !is_valid_app_key_slug(&spec.app.key) {
        items.push(blocked(
            "appspec",
            spec.app.key.clone(),
            "$.app.key",
            "invalid app.key slug",
            "app.key must match ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$",
        ));
    }

    if spec.app.name.trim().is_empty() {
        items.push(blocked(
            "appspec",
            spec.app.key.clone(),
            "$.app.name",
            "empty app.name",
            "app.name must not be blank",
        ));
    }

    if spec.capabilities.kernel_version.trim() != KERNEL_VERSION {
        items.push(blocked(
            "capability",
            spec.capabilities.kernel_version.clone(),
            "$.capabilities.kernel_version",
            "unsupported kernel_version",
            format!(
                "atom supports kernel_version '{KERNEL_VERSION}', spec requires '{}'",
                spec.capabilities.kernel_version
            ),
        ));
    }

    for (idx, cap) in spec.capabilities.required.iter().enumerate() {
        if !SUPPORTED_CAPABILITIES.contains(&cap.as_str()) {
            items.push(blocked(
                "capability",
                cap.clone(),
                format!("$.capabilities.required[{idx}]"),
                format!("unsupported capability '{cap}'"),
                format!(
                    "capability '{cap}' is not supported by this Atom runtime (supported: {})",
                    SUPPORTED_CAPABILITIES.join(", ")
                ),
            ));
        }
    }

    if let Some(min_ver) = spec.capabilities.min_object_coordination_version {
        if min_ver < 1 || min_ver > OBJECT_COORDINATION_VERSION {
            items.push(blocked(
                "capability",
                "object_coordination",
                "$.capabilities.min_object_coordination_version",
                "incompatible object_coordination version",
                format!(
                    "runtime object_coordination version is {OBJECT_COORDINATION_VERSION}, spec requires {min_ver}"
                ),
            ));
        }
    }

    for (idx, provider) in spec.auth.required_oauth_providers.iter().enumerate() {
        let trimmed = provider.trim();
        let configured = !trimmed.is_empty()
            && config
                .oidc_providers
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(trimmed));
        if !configured {
            items.push(blocked(
                "oauth_provider",
                provider.clone(),
                format!("$.auth.required_oauth_providers[{idx}]"),
                format!("required OAuth provider '{provider}' is not configured"),
                format!("OIDC provider '{trimmed}' is missing from server configuration"),
            ));
        }
    }

    // ─── Collections ─────────────────────────────────────────────────────────
    let mut collection_kinds = HashSet::new();
    let mut collection_profile_keys = HashSet::new();
    let mut collection_profile_ids = HashSet::new();
    for (idx, collection) in spec.collections.iter().enumerate() {
        let kind = collection.kind.trim();
        if kind.is_empty() {
            items.push(blocked(
                "collection",
                collection.kind.clone(),
                format!("$.collections[{idx}].kind"),
                "empty collection kind",
                "collection kind must not be blank",
            ));
        } else if !collection_kinds.insert(kind.to_string()) {
            items.push(blocked(
                "collection",
                kind,
                format!("$.collections[{idx}].kind"),
                format!("duplicate collection kind '{kind}'"),
                "each collection kind must be unique within an AppSpec",
            ));
        }

        if collection.display_name.trim().is_empty() {
            items.push(blocked(
                "collection",
                kind,
                format!("$.collections[{idx}].display_name"),
                "empty collection display_name",
                "collection display_name must not be blank",
            ));
        }

        let profile_key = collection.resolved_profile_key();
        if !collection_profile_keys.insert((kind.to_string(), profile_key.to_string())) {
            items.push(blocked(
                "collection",
                profile_key,
                format!("$.collections[{idx}].profile_key"),
                format!("duplicate profile_key '{profile_key}' for collection '{kind}'"),
                "profile_key must be unique per collection kind",
            ));
        }

        if let Some(pid) = collection.profile_id {
            if !collection_profile_ids.insert(pid) {
                items.push(blocked(
                    "collection",
                    kind,
                    format!("$.collections[{idx}].profile_id"),
                    format!("duplicate collection profile_id {pid}"),
                    "explicit profile_id must be unique across collections",
                ));
            }
        }

        if !matches!(
            collection.status.as_str(),
            "active" | "deprecated" | "disabled"
        ) {
            items.push(blocked(
                "collection",
                kind,
                format!("$.collections[{idx}].status"),
                format!("invalid collection status '{}'", collection.status),
                "collection status must be active, deprecated, or disabled",
            ));
        }

        if collection.schema.version < 1 {
            items.push(blocked(
                "profile_version",
                kind,
                format!("$.collections[{idx}].schema.version"),
                "collection schema.version must be >= 1",
                format!(
                    "collection '{kind}' declared invalid schema.version {}",
                    collection.schema.version
                ),
            ));
        }

        if !matches!(
            collection.schema.status.as_str(),
            "draft" | "active" | "deprecated" | "disabled"
        ) {
            items.push(blocked(
                "profile_version",
                kind,
                format!("$.collections[{idx}].schema.status"),
                format!("invalid schema status '{}'", collection.schema.status),
                "schema status must be draft, active, deprecated, or disabled",
            ));
        }

        if !collection.schema.json_schema.is_object() {
            items.push(blocked(
                "profile_version",
                kind,
                format!("$.collections[{idx}].schema.json_schema"),
                "collection json_schema must be a JSON object",
                "json_schema must be a JSON Schema object",
            ));
        } else if let Err(err) = jsonschema::JSONSchema::compile(&collection.schema.json_schema) {
            items.push(blocked(
                "profile_version",
                kind,
                format!("$.collections[{idx}].schema.json_schema"),
                format!("invalid JSON Schema for collection '{kind}'"),
                err.to_string(),
            ));
        }

        if let Some(ui) = &collection.schema.ui_schema {
            if !ui.is_object() {
                items.push(blocked(
                    "profile_version",
                    kind,
                    format!("$.collections[{idx}].schema.ui_schema"),
                    "collection ui_schema must be a JSON object",
                    "ui_schema must be a JSON object when provided",
                ));
            }
        }
    }

    // ─── Actions ─────────────────────────────────────────────────────────────
    let mut action_names = HashSet::new();
    for (idx, action) in spec.actions.iter().enumerate() {
        let name = action.name.trim();
        if name.is_empty() {
            items.push(blocked(
                "action",
                action.name.clone(),
                format!("$.actions[{idx}].name"),
                "empty action name",
                "action name must not be blank",
            ));
        } else if !action_names.insert(name.to_string()) {
            items.push(blocked(
                "action",
                name,
                format!("$.actions[{idx}].name"),
                format!("duplicate action '{name}'"),
                "action names must be unique",
            ));
        }

        let mut seen_app = HashSet::new();
        for (aidx, app) in action.applicability.iter().enumerate() {
            let norm_type = app
                .object_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            if let Some(ref ot) = norm_type {
                let expected_prefix = format!("{}:", app.object_kind.as_str());
                if !ot.starts_with(&expected_prefix) || ot.len() <= expected_prefix.len() {
                    items.push(blocked(
                        "action",
                        name,
                        format!("$.actions[{idx}].applicability[{aidx}].object_type"),
                        format!("invalid applicability object_type '{ot}'"),
                        format!(
                            "object_type must start with '{expected_prefix}' followed by a subtype"
                        ),
                    ));
                }
            }
            if !seen_app.insert((app.object_kind, norm_type)) {
                items.push(blocked(
                    "action",
                    name,
                    format!("$.actions[{idx}].applicability[{aidx}]"),
                    format!("duplicate applicability on action '{name}'"),
                    "applicability entries on an action must be unique",
                ));
            }
        }
    }

    // ─── Action Assignment Rules ─────────────────────────────────────────────
    let mut rule_keys = HashSet::new();
    let mut rule_ids = HashSet::new();
    let mut rule_tuples = HashSet::new();
    for (idx, rule) in spec.action_assignment_rules.iter().enumerate() {
        let key = rule.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "action_assignment_rule",
                rule.key.clone(),
                format!("$.action_assignment_rules[{idx}].key"),
                "empty action_assignment_rule key",
                "rule key must not be blank",
            ));
        } else if !rule_keys.insert(key.to_string()) {
            items.push(blocked(
                "action_assignment_rule",
                key,
                format!("$.action_assignment_rules[{idx}].key"),
                format!("duplicate action_assignment_rule key '{key}'"),
                "rule keys must be unique",
            ));
        }
        if let Some(id) = rule.id {
            if !rule_ids.insert(id) {
                items.push(blocked(
                    "action_assignment_rule",
                    key,
                    format!("$.action_assignment_rules[{idx}].id"),
                    format!("duplicate action_assignment_rule id {id}"),
                    "explicit rule IDs must be unique",
                ));
            }
        }
        let action_name = rule.action_name.trim();
        if action_name.is_empty() {
            items.push(blocked(
                "action_assignment_rule",
                key,
                format!("$.action_assignment_rules[{idx}].action_name"),
                "empty action_name on rule",
                "action_name must not be blank",
            ));
        }
        if !matches!(
            rule.decision.as_str(),
            "allow" | "deny" | "require_override"
        ) {
            items.push(blocked(
                "action_assignment_rule",
                key,
                format!("$.action_assignment_rules[{idx}].decision"),
                format!("invalid rule decision '{}'", rule.decision),
                "decision must be allow, deny, or require_override",
            ));
        }
        let norm_type = rule
            .object_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if !rule_tuples.insert((
            format!("{:?}", rule.entity_kind),
            action_name.to_string(),
            rule.object_kind,
            norm_type,
        )) {
            items.push(blocked(
                "action_assignment_rule",
                key,
                format!("$.action_assignment_rules[{idx}]"),
                format!("duplicate assignment rule tuple on '{key}'"),
                "each (entity_kind, action_name, object_kind, object_type) tuple must be unique",
            ));
        }
    }

    // ─── Object Groups & Acyclic Hierarchy ───────────────────────────────────
    let mut group_keys = HashSet::new();
    let mut group_ids = HashSet::new();
    let mut group_names = HashSet::new();
    let mut group_parent_map: HashMap<String, Option<String>> = HashMap::new();
    let mut resolved_group_ids: HashMap<String, Uuid> = HashMap::new();

    for (idx, group) in spec.object_groups.iter().enumerate() {
        let key = group.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "object_group",
                group.key.clone(),
                format!("$.object_groups[{idx}].key"),
                "empty object_group key",
                "object_group key must not be blank",
            ));
        } else if !group_keys.insert(key.to_string()) {
            items.push(blocked(
                "object_group",
                key,
                format!("$.object_groups[{idx}].key"),
                format!("duplicate object_group key '{key}'"),
                "object_group keys must be unique",
            ));
        } else {
            group_parent_map.insert(
                key.to_string(),
                group
                    .parent_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
            );
            resolved_group_ids.insert(key.to_string(), group.resolved_id(spec.app.tenant_id));
        }

        if let Some(id) = group.id {
            if !group_ids.insert(id) {
                items.push(blocked(
                    "object_group",
                    key,
                    format!("$.object_groups[{idx}].id"),
                    format!("duplicate object_group id {id}"),
                    "explicit object_group IDs must be unique",
                ));
            }
        }

        let name = group.name.trim();
        if name.is_empty() {
            items.push(blocked(
                "object_group",
                key,
                format!("$.object_groups[{idx}].name"),
                "empty object_group name",
                "object_group name must not be blank",
            ));
        } else if !group_names.insert(name.to_string()) {
            items.push(blocked(
                "object_group",
                key,
                format!("$.object_groups[{idx}].name"),
                format!("duplicate object_group name '{name}'"),
                "object_group names must be unique within the tenant",
            ));
        }

        if let Some(attrs) = &group.attributes {
            if !attrs.is_object() {
                items.push(blocked(
                    "object_group",
                    key,
                    format!("$.object_groups[{idx}].attributes"),
                    "object_group attributes must be a JSON object",
                    "attributes must be a JSON object",
                ));
            } else if attrs
                .as_object()
                .is_some_and(|obj| obj.contains_key("parent_group_id"))
            {
                items.push(blocked(
                    "object_group",
                    key,
                    format!("$.object_groups[{idx}].attributes.parent_group_id"),
                    "parent_group_id attribute is forbidden",
                    "use object_groups[].parent_key instead of attributes.parent_group_id",
                ));
            }
        }
    }

    for (idx, group) in spec.object_groups.iter().enumerate() {
        let key = group.key.trim();
        let Some(parent_key) = group
            .parent_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if parent_key == key {
            items.push(blocked(
                "object_group",
                key,
                format!("$.object_groups[{idx}].parent_key"),
                format!("object_group '{key}' cannot be its own parent"),
                "self-referential parent_key is forbidden",
            ));
            continue;
        }
        if !group_parent_map.contains_key(parent_key) {
            items.push(blocked(
                "object_group",
                key,
                format!("$.object_groups[{idx}].parent_key"),
                format!("unknown parent_key '{parent_key}' on object_group '{key}'"),
                "parent_key must reference a declared object_groups[].key",
            ));
            continue;
        }
        let mut visited = HashSet::new();
        visited.insert(key.to_string());
        let mut cursor = Some(parent_key.to_string());
        while let Some(curr) = cursor {
            if !visited.insert(curr.clone()) {
                items.push(blocked(
                    "object_group",
                    key,
                    format!("$.object_groups[{idx}].parent_key"),
                    format!("hierarchy cycle detected involving object_group '{key}'"),
                    "object_group parent_key chain must be acyclic",
                ));
                break;
            }
            cursor = group_parent_map.get(&curr).cloned().flatten();
        }
    }

    // ─── Permission Blocks ───────────────────────────────────────────────────
    let mut block_keys = HashSet::new();
    let mut block_ids = HashSet::new();
    for (idx, block) in spec.permission_blocks.iter().enumerate() {
        let key = block.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "permission_block",
                block.key.clone(),
                format!("$.permission_blocks[{idx}].key"),
                "empty permission_block key",
                "permission_block key must not be blank",
            ));
        } else if !block_keys.insert(key.to_string()) {
            items.push(blocked(
                "permission_block",
                key,
                format!("$.permission_blocks[{idx}].key"),
                format!("duplicate permission_block key '{key}'"),
                "permission_block keys must be unique",
            ));
        }

        if let Some(id) = block.id {
            if !block_ids.insert(id) {
                items.push(blocked(
                    "permission_block",
                    key,
                    format!("$.permission_blocks[{idx}].id"),
                    format!("duplicate permission_block id {id}"),
                    "explicit permission_block IDs must be unique",
                ));
            }
        }

        if block.actions.is_empty() || block.actions.iter().any(|a| a.trim().is_empty()) {
            items.push(blocked(
                "permission_block",
                key,
                format!("$.permission_blocks[{idx}].actions"),
                "permission_block must declare non-empty actions",
                "actions must contain at least one non-empty action name",
            ));
        }

        if let Some(conds) = &block.conditions {
            if !conds.is_object() {
                items.push(blocked(
                    "permission_block",
                    key,
                    format!("$.permission_blocks[{idx}].conditions"),
                    "permission_block conditions must be a JSON object",
                    "conditions must be a JSON object when provided",
                ));
            }
        }

        validate_scope(
            spec.app.tenant_id,
            key,
            idx,
            &block.scope,
            &resolved_group_ids,
            &mut items,
        );
    }

    // ─── Roles ───────────────────────────────────────────────────────────────
    let mut role_keys = HashSet::new();
    let mut role_ids = HashSet::new();
    let mut role_names = HashSet::new();
    let mut role_name_to_key = HashMap::new();
    for (idx, role) in spec.roles.iter().enumerate() {
        let key = role.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "role",
                role.key.clone(),
                format!("$.roles[{idx}].key"),
                "empty role key",
                "role key must not be blank",
            ));
        } else if !role_keys.insert(key.to_string()) {
            items.push(blocked(
                "role",
                key,
                format!("$.roles[{idx}].key"),
                format!("duplicate role key '{key}'"),
                "role keys must be unique",
            ));
        }

        if let Some(id) = role.id {
            if !role_ids.insert(id) {
                items.push(blocked(
                    "role",
                    key,
                    format!("$.roles[{idx}].id"),
                    format!("duplicate role id {id}"),
                    "explicit role IDs must be unique",
                ));
            }
        }

        let name = role.name.trim();
        if name.is_empty() {
            items.push(blocked(
                "role",
                key,
                format!("$.roles[{idx}].name"),
                "empty role name",
                "role name must not be blank",
            ));
        } else if !role_names.insert(name.to_string()) {
            items.push(blocked(
                "role",
                key,
                format!("$.roles[{idx}].name"),
                format!("duplicate role name '{name}'"),
                "role names must be unique within the tenant",
            ));
        } else {
            role_name_to_key.insert(name.to_string(), key.to_string());
        }

        for (bidx, block_ref) in role.permission_blocks.iter().enumerate() {
            let trimmed = block_ref.trim();
            if trimmed.is_empty()
                || (!block_keys.contains(trimmed) && Uuid::parse_str(trimmed).is_err())
            {
                items.push(blocked(
                    "role",
                    key,
                    format!("$.roles[{idx}].permission_blocks[{bidx}]"),
                    format!("unresolved permission_block reference '{block_ref}'"),
                    "permission_blocks entries must reference a declared permission_block key or UUID",
                ));
            }
        }
    }

    // ─── Auth Default Member Roles ───────────────────────────────────────────
    if spec.app.tenant_id.is_none() && !spec.auth.default_member_roles.is_empty() {
        items.push(blocked(
            "default_member_role",
            spec.app.key.clone(),
            "$.auth.default_member_roles",
            "default_member_roles requires app.tenant_id",
            "platform-level AppSpecs (tenant_id = null) cannot bind tenant_default_member_roles",
        ));
    }
    let mut seen_default_roles = HashSet::new();
    for (idx, role_ref) in spec.auth.default_member_roles.iter().enumerate() {
        let trimmed = role_ref.trim();
        if trimmed.is_empty()
            || (!role_keys.contains(trimmed)
                && !role_name_to_key.contains_key(trimmed)
                && Uuid::parse_str(trimmed).is_err())
        {
            items.push(blocked(
                "default_member_role",
                role_ref.clone(),
                format!("$.auth.default_member_roles[{idx}]"),
                format!("unresolved default_member_role '{role_ref}'"),
                "default_member_roles must reference a declared role key/name or UUID",
            ));
        } else if !seen_default_roles.insert(trimmed.to_string()) {
            items.push(blocked(
                "default_member_role",
                trimmed,
                format!("$.auth.default_member_roles[{idx}]"),
                format!("duplicate default_member_role '{trimmed}'"),
                "default_member_roles entries must be unique",
            ));
        }
    }

    // ─── Role Assignments ────────────────────────────────────────────────────
    let mut assignment_keys = HashSet::new();
    let mut assignment_ids = HashSet::new();
    for (idx, assignment) in spec.role_assignments.iter().enumerate() {
        let key = assignment.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "role_assignment",
                assignment.key.clone(),
                format!("$.role_assignments[{idx}].key"),
                "empty role_assignment key",
                "role_assignment key must not be blank",
            ));
        } else if !assignment_keys.insert(key.to_string()) {
            items.push(blocked(
                "role_assignment",
                key,
                format!("$.role_assignments[{idx}].key"),
                format!("duplicate role_assignment key '{key}'"),
                "role_assignment keys must be unique",
            ));
        }

        if let Some(id) = assignment.id {
            if !assignment_ids.insert(id) {
                items.push(blocked(
                    "role_assignment",
                    key,
                    format!("$.role_assignments[{idx}].id"),
                    format!("duplicate role_assignment id {id}"),
                    "explicit role_assignment IDs must be unique",
                ));
            }
        }

        let role_ref = assignment.role.trim();
        if role_ref.is_empty()
            || (!role_keys.contains(role_ref)
                && !role_name_to_key.contains_key(role_ref)
                && Uuid::parse_str(role_ref).is_err())
        {
            items.push(blocked(
                "role_assignment",
                key,
                format!("$.role_assignments[{idx}].role"),
                format!("unresolved role reference '{}'", assignment.role),
                "role_assignments[].role must reference a declared role key/name or UUID",
            ));
        }
    }

    // ─── API Endpoints ───────────────────────────────────────────────────────
    let mut endpoint_keys = HashSet::new();
    let mut endpoint_ids = HashSet::new();
    let mut active_method_paths = HashSet::new();
    for (idx, ep) in spec.api_endpoints.iter().enumerate() {
        let key = ep.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "api_endpoint",
                ep.key.clone(),
                format!("$.api_endpoints[{idx}].key"),
                "empty api_endpoint key",
                "api_endpoint key must not be blank",
            ));
        } else if !endpoint_keys.insert(key.to_string()) {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].key"),
                format!("duplicate api_endpoint key '{key}'"),
                "api_endpoint keys must be unique",
            ));
        }

        if let Some(id) = ep.id {
            if !endpoint_ids.insert(id) {
                items.push(blocked(
                    "api_endpoint",
                    key,
                    format!("$.api_endpoints[{idx}].id"),
                    format!("duplicate api_endpoint id {id}"),
                    "explicit api_endpoint IDs must be unique",
                ));
            }
        }

        if ep.name.trim().is_empty() {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].name"),
                "empty api_endpoint name",
                "api_endpoint name must not be blank",
            ));
        }

        let method = ep.method.trim().to_ascii_uppercase();
        if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].method"),
                format!("unsupported HTTP method '{}'", ep.method),
                "method must be GET, POST, PUT, PATCH, or DELETE",
            ));
        }

        let path = ep.path.trim();
        if !path.starts_with("/api/custom/")
            || path.len() <= "/api/custom/".len()
            || path.contains("//")
            || path.contains("..")
            || path.contains('?')
            || path.contains('#')
        {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].path"),
                format!("invalid api_endpoint path '{}'", ep.path),
                "path must start with '/api/custom/' with a non-empty suffix and no '//', '..', '?', or '#'",
            ));
        }

        if !matches!(ep.operation_kind.as_str(), "query" | "mutation") {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].operation_kind"),
                format!("unsupported operation_kind '{}'", ep.operation_kind),
                "operation_kind must be query or mutation",
            ));
        }

        let graphql_lower = ep.graphql.to_ascii_lowercase();
        if ep.graphql.trim().is_empty() {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].graphql"),
                "empty GraphQL document on api_endpoint",
                "graphql must not be blank",
            ));
        } else if graphql_lower.contains("__schema")
            || graphql_lower.contains("__type")
            || graphql_lower.contains("introspectionquery")
        {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].graphql"),
                "api_endpoint cannot execute GraphQL introspection",
                "GraphQL introspection fields are forbidden in custom endpoints",
            ));
        } else {
            for legacy in ["createDomain", "createClient", "createChannel"] {
                if ep.graphql.contains(legacy) {
                    items.push(blocked(
                        "api_endpoint",
                        key,
                        format!("$.api_endpoints[{idx}].graphql"),
                        format!("forbidden legacy GraphQL operation '{legacy}'"),
                        "custom endpoints must use generic Atom GraphQL operations",
                    ));
                }
            }
        }

        let auth_mode = ep.auth_mode.as_deref().unwrap_or("caller_context");
        match auth_mode {
            "caller_context" => {}
            "service_context" if ep.service_entity_id.is_some() => {}
            "service_context" => items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].service_entity_id"),
                "service_context endpoint missing service_entity_id",
                "auth_mode 'service_context' requires service_entity_id",
            )),
            other => items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].auth_mode"),
                format!("unsupported auth_mode '{other}'"),
                "auth_mode must be caller_context or service_context",
            )),
        }

        let status = ep.status.as_deref().unwrap_or("draft");
        if !matches!(status, "draft" | "active" | "disabled") {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].status"),
                format!("unsupported api_endpoint status '{status}'"),
                "status must be draft, active, or disabled",
            ));
        } else if status == "active" && !active_method_paths.insert((method, path.to_string())) {
            items.push(blocked(
                "api_endpoint",
                key,
                format!("$.api_endpoints[{idx}].path"),
                format!("duplicate active endpoint for {path}"),
                "only one active api_endpoint may bind a given (method, path)",
            ));
        }

        for (field, val) in [
            ("variables_mapping", &ep.variables_mapping),
            ("request_schema", &ep.request_schema),
            ("response_mapping", &ep.response_mapping),
        ] {
            if let Some(v) = val {
                if !v.is_null() && !v.is_object() {
                    items.push(blocked(
                        "api_endpoint",
                        key,
                        format!("$.api_endpoints[{idx}].{field}"),
                        format!("{field} must be a JSON object"),
                        format!("{field} must be a JSON object or null"),
                    ));
                }
            }
        }
    }

    // ─── Secret References ───────────────────────────────────────────────────
    let mut secret_keys = HashSet::new();
    for (idx, secret) in spec.secrets.iter().enumerate() {
        let key = secret.key.trim();
        if key.is_empty() {
            items.push(blocked(
                "secret",
                secret.key.clone(),
                format!("$.secrets[{idx}].key"),
                "empty secret key",
                "secret key must not be blank",
            ));
        } else if !secret_keys.insert(key.to_string()) {
            items.push(blocked(
                "secret",
                key,
                format!("$.secrets[{idx}].key"),
                format!("duplicate secret key '{key}'"),
                "secret keys must be unique",
            ));
        }

        if let Some(prefix) = contains_raw_secret(&secret.key) {
            items.push(blocked(
                "secret",
                key,
                format!("$.secrets[{idx}].key"),
                "raw secret value detected in secret key",
                format!("secrets must never contain raw secret material (matched '{prefix}')"),
            ));
        }
        if let Some(env_var) = &secret.env_var {
            if let Some(prefix) = contains_raw_secret(env_var) {
                items.push(blocked(
                    "secret",
                    key,
                    format!("$.secrets[{idx}].env_var"),
                    "raw secret value detected in env_var",
                    format!(
                        "env_var must be a variable name, not a raw secret (matched '{prefix}')"
                    ),
                ));
            } else if !is_valid_env_var_name(env_var) {
                items.push(blocked(
                    "secret",
                    key,
                    format!("$.secrets[{idx}].env_var"),
                    format!("invalid env_var name '{env_var}'"),
                    "env_var must match ^[A-Z][A-Z0-9_]{1,63}$",
                ));
            }
        }
        if let Some(desc) = &secret.description {
            if let Some(prefix) = contains_raw_secret(desc) {
                items.push(blocked(
                    "secret",
                    key,
                    format!("$.secrets[{idx}].description"),
                    "raw secret value detected in secret description",
                    format!("secrets[].description must never contain raw secret material (matched '{prefix}')"),
                ));
            }
        }

        match secret.kind {
            SecretRefKind::Env => {
                let Some(env_var) = secret.env_var.as_deref() else {
                    items.push(blocked(
                        "secret",
                        key,
                        format!("$.secrets[{idx}].env_var"),
                        format!("secret '{key}' of kind 'env' requires env_var"),
                        "env secret references must specify env_var",
                    ));
                    continue;
                };
                if secret.required
                    && is_valid_env_var_name(env_var)
                    && std::env::var_os(env_var).is_none_or(|v| v.is_empty())
                {
                    items.push(blocked(
                        "secret",
                        key,
                        format!("$.secrets[{idx}].env_var"),
                        format!("required environment variable '{env_var}' is not set"),
                        format!("set '{env_var}' in the Atom runtime environment before applying"),
                    ));
                }
            }
            SecretRefKind::OidcProvider => {
                if secret.required {
                    let has_provider = config
                        .oidc_providers
                        .iter()
                        .any(|p| p.name.eq_ignore_ascii_case(key));
                    let has_env = secret
                        .env_var
                        .as_deref()
                        .filter(|v| is_valid_env_var_name(v))
                        .is_some_and(|v| std::env::var_os(v).is_some_and(|val| !val.is_empty()));
                    if !has_provider && !has_env {
                        items.push(blocked(
                            "secret",
                            key,
                            format!("$.secrets[{idx}]"),
                            format!("required OIDC provider secret '{key}' is not configured"),
                            "configure the OIDC provider credentials in the Atom runtime environment",
                        ));
                    }
                }
            }
            SecretRefKind::Smtp => {
                if secret.required && config.smtp.is_none() {
                    items.push(blocked(
                        "secret",
                        key,
                        format!("$.secrets[{idx}]"),
                        "required SMTP configuration is missing",
                        "configure ATOM_SMTP_HOST and ATOM_SMTP_FROM before applying",
                    ));
                }
            }
            SecretRefKind::SigningKey => {
                if secret.required && config.signing_keys.key_encryption_key.is_none() {
                    items.push(blocked(
                        "secret",
                        key,
                        format!("$.secrets[{idx}]"),
                        "required ATOM_KEY_ENCRYPTION_KEY is not configured",
                        "set ATOM_KEY_ENCRYPTION_KEY before applying",
                    ));
                }
            }
        }
    }

    items
}

fn validate_scope(
    app_tenant_id: Option<Uuid>,
    block_key: &str,
    block_idx: usize,
    scope: &AppScopeSpec,
    resolved_group_ids: &HashMap<String, Uuid>,
    items: &mut Vec<PlanDiffItem>,
) {
    let path_prefix = format!("$.permission_blocks[{block_idx}].scope");
    let has_kind = scope.object_kind.is_some();
    let has_type = scope.object_type.is_some();
    let has_object = scope.object_id.is_some();
    let has_group_id = scope.group_id.is_some();
    let has_group_key = scope
        .group_key
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());

    if let (Some(app_tid), Some(scope_tid)) = (app_tenant_id, scope.tenant_id) {
        if app_tid != scope_tid {
            items.push(blocked(
                "permission_block",
                block_key,
                format!("{path_prefix}.tenant_id"),
                format!("permission_block '{block_key}' crosses tenant boundary"),
                format!("scope.tenant_id ({scope_tid}) must match app.tenant_id ({app_tid})"),
            ));
        }
    }

    if !scope.mode.is_group() && (has_group_id || has_group_key) {
        items.push(blocked(
            "permission_block",
            block_key,
            path_prefix.clone(),
            format!(
                "non-group scope '{}' cannot set group_id or group_key",
                scope.mode.as_str()
            ),
            "only group* scope modes accept group_id / group_key",
        ));
    }

    let effective_tenant = scope.tenant_id.or(app_tenant_id);

    match scope.mode {
        ScopeMode::Platform => {
            if app_tenant_id.is_some() {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.mode"),
                    "tenant-scoped AppSpec cannot declare a platform permission block",
                    "platform scope is reserved for platform-level AppSpecs (app.tenant_id = null)",
                ));
            }
            if scope.tenant_id.is_some() || has_kind || has_type || has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix,
                    "platform scope takes no tenant_id/object_kind/object_type/object_id",
                    "remove extra scope fields for platform mode",
                ));
            }
        }
        ScopeMode::Tenant => {
            if effective_tenant.is_none() {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.tenant_id"),
                    "tenant scope requires tenant_id",
                    "specify scope.tenant_id or app.tenant_id",
                ));
            }
            if has_kind || has_type || has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix,
                    "tenant scope takes no object_kind/object_type/object_id",
                    "remove object fields for tenant mode",
                ));
            }
        }
        ScopeMode::ObjectKind => {
            if !has_kind {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.object_kind"),
                    "object_kind scope requires object_kind",
                    "specify scope.object_kind",
                ));
            }
            if has_type || has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix,
                    "object_kind scope takes no object_type/object_id",
                    "remove object_type and object_id for object_kind mode",
                ));
            }
        }
        ScopeMode::ObjectType => {
            if !has_kind || !has_type {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix.clone(),
                    "object_type scope requires object_kind and object_type",
                    "specify both scope.object_kind and scope.object_type",
                ));
            } else if let (Some(kind), Some(ot)) = (scope.object_kind, scope.object_type.as_deref())
            {
                let prefix = format!("{}:", kind.as_str());
                if !ot.starts_with(&prefix) || ot[prefix.len()..].trim().is_empty() {
                    items.push(blocked(
                        "permission_block",
                        block_key,
                        format!("{path_prefix}.object_type"),
                        format!("invalid object_type '{ot}'"),
                        format!("object_type must be '{prefix}<subtype>'"),
                    ));
                }
            }
            if has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.object_id"),
                    "object_type scope takes no object_id",
                    "remove object_id for object_type mode",
                ));
            }
        }
        ScopeMode::Object => {
            if !has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.object_id"),
                    "object scope requires object_id",
                    "specify scope.object_id",
                ));
            }
            if has_kind || has_type {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix,
                    "object scope takes no object_kind/object_type",
                    "remove object_kind and object_type for object mode",
                ));
            }
        }
        ScopeMode::Group | ScopeMode::GroupChildGroups | ScopeMode::GroupDescendantGroups => {
            if effective_tenant.is_none() {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.tenant_id"),
                    "group scope requires tenant_id",
                    "specify scope.tenant_id or app.tenant_id",
                ));
            }
            validate_scope_group_ref(block_key, &path_prefix, scope, resolved_group_ids, items);
            if has_kind || has_type || has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix,
                    "group membership scope takes no object_kind/object_type/object_id",
                    "remove object fields for this group scope mode",
                ));
            }
        }
        ScopeMode::GroupDirectObjects | ScopeMode::GroupDescendantObjects => {
            if effective_tenant.is_none() {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.tenant_id"),
                    "group object scope requires tenant_id",
                    "specify scope.tenant_id or app.tenant_id",
                ));
            }
            validate_scope_group_ref(block_key, &path_prefix, scope, resolved_group_ids, items);
            if !matches!(
                scope.object_kind,
                Some(ObjectKind::Entity) | Some(ObjectKind::Resource)
            ) {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.object_kind"),
                    "group object scope requires object_kind 'entity' or 'resource'",
                    "set scope.object_kind to 'entity' or 'resource'",
                ));
            }
            match (scope.object_kind, scope.object_type.as_deref()) {
                (Some(kind), Some(ot)) => {
                    let prefix = format!("{}:", kind.as_str());
                    if !ot.starts_with(&prefix) || ot[prefix.len()..].trim().is_empty() {
                        items.push(blocked(
                            "permission_block",
                            block_key,
                            format!("{path_prefix}.object_type"),
                            format!("invalid object_type '{ot}'"),
                            format!("object_type must be '{prefix}<subtype>'"),
                        ));
                    }
                }
                (_, None) => {
                    items.push(blocked(
                        "permission_block",
                        block_key,
                        format!("{path_prefix}.object_type"),
                        "group object scope requires object_type",
                        "specify scope.object_type (e.g. 'resource:channel')",
                    ));
                }
                _ => {}
            }
            if has_object {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.object_id"),
                    "group object scope takes no object_id",
                    "remove object_id for group object scope",
                ));
            }
        }
        ScopeMode::Owner => {
            if has_object || has_group_id || has_group_key {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    path_prefix.clone(),
                    "owner scope cannot include object_id, group_id, or group_key",
                    "remove object_id/group_id/group_key from owner scope",
                ));
            }
            if let Some(kind) = scope.object_kind {
                if kind != ObjectKind::Resource {
                    items.push(blocked(
                        "permission_block",
                        block_key,
                        format!("{path_prefix}.object_kind"),
                        "owner scope object_kind must be 'resource'",
                        format!("got '{}', expected 'resource'", kind.as_str()),
                    ));
                }
            }
            if let Some(ot) = scope.object_type.as_deref() {
                if scope.object_kind != Some(ObjectKind::Resource) {
                    items.push(blocked(
                        "permission_block",
                        block_key,
                        format!("{path_prefix}.object_kind"),
                        "owner scope object_type requires object_kind = 'resource'",
                        "set scope.object_kind to 'resource' when specifying object_type",
                    ));
                }
                let suffix = ot.strip_prefix("resource:").unwrap_or("");
                if !ot.starts_with("resource:") || suffix.trim().is_empty() {
                    items.push(blocked(
                        "permission_block",
                        block_key,
                        format!("{path_prefix}.object_type"),
                        format!("invalid owner object_type '{ot}'"),
                        "owner scope object_type must be 'resource:<kind>' with a non-empty kind",
                    ));
                }
            }
        }
    }
}

fn validate_scope_group_ref(
    block_key: &str,
    path_prefix: &str,
    scope: &AppScopeSpec,
    resolved_group_ids: &HashMap<String, Uuid>,
    items: &mut Vec<PlanDiffItem>,
) {
    let key_opt = scope
        .group_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (key_opt, scope.group_id) {
        (None, None) => {
            items.push(blocked(
                "permission_block",
                block_key,
                path_prefix.to_string(),
                "group scope requires group_key or group_id",
                "specify scope.group_key (referencing object_groups[].key) or scope.group_id",
            ));
        }
        (Some(gk), gid_opt) => {
            if let Some(resolved_id) = resolved_group_ids.get(gk) {
                if let Some(gid) = gid_opt {
                    if gid != *resolved_id {
                        items.push(blocked(
                            "permission_block",
                            block_key,
                            format!("{path_prefix}.group_id"),
                            format!("group_id {gid} conflicts with group_key '{gk}'"),
                            format!("group_key '{gk}' resolves to {resolved_id}"),
                        ));
                    }
                }
            } else {
                items.push(blocked(
                    "permission_block",
                    block_key,
                    format!("{path_prefix}.group_key"),
                    format!("unknown group_key '{gk}'"),
                    "scope.group_key must reference a declared object_groups[].key",
                ));
            }
        }
        (None, Some(_)) => {}
    }
}

/// Validates live `resources` rows against a proposed enforced collection `json_schema`
/// using `crate::schema::validate_json_schema`.
pub fn validate_live_resources_against_schema(
    collection_kind: &str,
    json_schema: &Value,
    resources: &[(Uuid, Value)],
) -> Option<PlanDiffItem> {
    if resources.is_empty() {
        return None;
    }
    if json_schema.as_object().is_some_and(|obj| obj.is_empty()) {
        return None;
    }
    if jsonschema::JSONSchema::compile(json_schema).is_err() {
        return None;
    }

    let mut failing_count: i64 = 0;
    let mut sample_ids = Vec::new();
    let mut first_error = None;

    for (id, attrs) in resources {
        if let Err(err) = validate_json_schema(json_schema, attrs) {
            failing_count += 1;
            if sample_ids.len() < MAX_INCOMPATIBLE_SAMPLES {
                sample_ids.push(*id);
            }
            if first_error.is_none() {
                first_error = Some(err.to_string());
            }
        }
    }

    if failing_count == 0 {
        return None;
    }

    Some(PlanDiffItem {
        action: PlanAction::BlockedIncompatible,
        resource_kind: "collection".to_string(),
        key: collection_kind.to_string(),
        target_id: None,
        path: Some(format!("collections.{collection_kind}.schema.json_schema")),
        summary: format!(
            "{failing_count} live '{collection_kind}' resource(s) fail proposed enforced JSON Schema"
        ),
        reason: first_error,
        affected_count: Some(failing_count),
        sample_ids,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        appspec::model::{
            AppActionApplicabilitySpec, AppActionSpec, AppApiEndpointSpec, AppAuthSpec,
            AppCollectionSchemaSpec, AppCollectionSpec, AppEnvironment, AppMetadata,
            AppObjectGroupSpec, AppPermissionBlockSpec, AppRoleSpec, AppSecretRefSpec,
            CapabilityRequirements, APPSPEC_SCHEMA_VERSION,
        },
        models::enums::Effect,
    };

    fn minimal_spec(tenant_id: Option<Uuid>) -> AppSpecV1 {
        AppSpecV1 {
            schema_version: APPSPEC_SCHEMA_VERSION,
            app: AppMetadata {
                id: Uuid::new_v4(),
                key: "crm-app".to_string(),
                name: "CRM App".to_string(),
                environment: AppEnvironment::Development,
                tenant_id,
            },
            capabilities: CapabilityRequirements {
                kernel_version: KERNEL_VERSION.to_string(),
                required: vec![
                    "resource_profiles".to_string(),
                    "collection_authz".to_string(),
                ],
                min_object_coordination_version: Some(1),
            },
            auth: AppAuthSpec::default(),
            collections: vec![AppCollectionSpec {
                kind: "deal".to_string(),
                profile_id: None,
                profile_key: None,
                display_name: "Deals".to_string(),
                description: None,
                enforced: true,
                status: "active".to_string(),
                schema: AppCollectionSchemaSpec {
                    version: 1,
                    json_schema: json!({
                        "type": "object",
                        "required": ["amount"],
                        "properties": { "amount": { "type": "number" } }
                    }),
                    ui_schema: None,
                    status: "active".to_string(),
                },
            }],
            actions: vec![AppActionSpec {
                name: "deal.close".to_string(),
                description: None,
                applicability: vec![AppActionApplicabilitySpec {
                    object_kind: ObjectKind::Resource,
                    object_type: Some("resource:deal".to_string()),
                }],
            }],
            action_assignment_rules: vec![],
            object_groups: vec![AppObjectGroupSpec {
                key: "west".to_string(),
                id: None,
                name: "West Region".to_string(),
                description: None,
                parent_key: None,
                attributes: None,
            }],
            permission_blocks: vec![AppPermissionBlockSpec {
                key: "deal_owner".to_string(),
                id: None,
                scope: AppScopeSpec {
                    mode: ScopeMode::Owner,
                    tenant_id,
                    object_kind: Some(ObjectKind::Resource),
                    object_type: Some("resource:deal".to_string()),
                    object_id: None,
                    group_key: None,
                    group_id: None,
                },
                actions: vec!["read".to_string()],
                effect: Effect::Allow,
                conditions: None,
            }],
            roles: vec![AppRoleSpec {
                key: "member".to_string(),
                id: None,
                name: "Member".to_string(),
                description: None,
                permission_blocks: vec!["deal_owner".to_string()],
            }],
            role_assignments: vec![],
            api_endpoints: vec![AppApiEndpointSpec {
                key: "list_deals".to_string(),
                id: None,
                name: "List Deals".to_string(),
                description: None,
                method: "GET".to_string(),
                path: "/api/custom/deals".to_string(),
                operation_kind: "query".to_string(),
                graphql: "query { resources(kind: \"deal\") { id } }".to_string(),
                auth_mode: None,
                service_entity_id: None,
                variables_mapping: None,
                request_schema: None,
                response_mapping: None,
                status: Some("active".to_string()),
            }],
            secrets: vec![],
        }
    }

    #[test]
    fn valid_spec_passes_with_zero_incompatibilities() {
        let tid = Uuid::new_v4();
        let mut spec = minimal_spec(Some(tid));
        spec.auth.default_member_roles = vec!["member".to_string()];
        let cfg = Config::for_tests();
        let items = validate_spec(&spec, &cfg);
        assert!(items.is_empty(), "expected no errors, got: {items:?}");
    }

    #[test]
    fn invalid_collection_schemas_and_versions_are_blocked() {
        let tid = Uuid::new_v4();
        let mut spec = minimal_spec(Some(tid));
        spec.collections[0].schema.version = 0;
        spec.collections[0].schema.json_schema = json!({ "type": "not-a-json-schema-type" });
        let cfg = Config::for_tests();
        let items = validate_spec(&spec, &cfg);
        assert!(
            items
                .iter()
                .any(|i| i.path.as_deref() == Some("$.collections[0].schema.version")),
            "expected version error, got: {items:?}"
        );
        assert!(
            items
                .iter()
                .any(|i| i.path.as_deref() == Some("$.collections[0].schema.json_schema")),
            "expected json_schema compile error, got: {items:?}"
        );

        spec.collections[0].schema.version = 1;
        spec.collections[0].schema.json_schema = json!("not-an-object");
        let items = validate_spec(&spec, &cfg);
        assert!(
            items
                .iter()
                .any(|i| i.path.as_deref() == Some("$.collections[0].schema.json_schema")),
            "expected non-object json_schema error, got: {items:?}"
        );
    }

    #[test]
    fn raw_secrets_and_invalid_secret_refs_are_rejected() {
        let tid = Uuid::new_v4();
        let cfg = Config::for_tests();

        let mut spec = minimal_spec(Some(tid));
        spec.secrets = vec![
            AppSecretRefSpec {
                key: "atom_1234_deadbeef".to_string(),
                kind: SecretRefKind::Env,
                env_var: Some("bad-name".to_string()),
                description: Some("Contains sk_live_secret123".to_string()),
                required: false,
            },
            AppSecretRefSpec {
                key: "pem_leak".to_string(),
                kind: SecretRefKind::Env,
                env_var: Some("VALID_ENV_VAR_NAME".to_string()),
                description: Some("-----BEGIN PRIVATE KEY-----".to_string()),
                required: false,
            },
            AppSecretRefSpec {
                key: "missing_env".to_string(),
                kind: SecretRefKind::Env,
                env_var: Some("ATOM_TEST_APPSPEC_DEFINITELY_UNSET_VAR_98765".to_string()),
                description: None,
                required: true,
            },
        ];

        let items = validate_spec(&spec, &cfg);
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.secrets[0].key")));
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.secrets[0].env_var")));
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.secrets[0].description")));
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.secrets[1].description")));
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.secrets[2].env_var")));

        // An existing env var (like PATH) passes without leaking its value.
        let mut ok_spec = minimal_spec(Some(tid));
        ok_spec.secrets = vec![AppSecretRefSpec {
            key: "runtime_path".to_string(),
            kind: SecretRefKind::Env,
            env_var: Some("PATH".to_string()),
            description: Some("Standard runtime path var".to_string()),
            required: true,
        }];
        let ok_items = validate_spec(&ok_spec, &cfg);
        assert!(ok_items.is_empty(), "got: {ok_items:?}");
    }

    #[test]
    fn scope_mode_owner_validation_enforces_m2_rules() {
        let tid = Uuid::new_v4();
        let cfg = Config::for_tests();

        // Valid: no object_kind/object_type
        let mut spec = minimal_spec(Some(tid));
        spec.permission_blocks[0].scope = AppScopeSpec {
            mode: ScopeMode::Owner,
            tenant_id: Some(tid),
            object_kind: None,
            object_type: None,
            object_id: None,
            group_key: None,
            group_id: None,
        };
        assert!(validate_spec(&spec, &cfg).is_empty());

        // Valid: object_kind = Resource, object_type = None
        spec.permission_blocks[0].scope.object_kind = Some(ObjectKind::Resource);
        assert!(validate_spec(&spec, &cfg).is_empty());

        // Invalid: object_kind != Resource
        spec.permission_blocks[0].scope.object_kind = Some(ObjectKind::Entity);
        assert!(!validate_spec(&spec, &cfg).is_empty());

        // Invalid: object_type without resource:<kind>
        spec.permission_blocks[0].scope.object_kind = Some(ObjectKind::Resource);
        spec.permission_blocks[0].scope.object_type = Some("deal".to_string());
        assert!(!validate_spec(&spec, &cfg).is_empty());

        // Invalid: object_type with empty suffix
        spec.permission_blocks[0].scope.object_type = Some("resource:   ".to_string());
        assert!(!validate_spec(&spec, &cfg).is_empty());

        // Invalid: owner scope with object_id or group_key
        spec.permission_blocks[0].scope.object_type = Some("resource:deal".to_string());
        spec.permission_blocks[0].scope.object_id = Some(Uuid::new_v4());
        assert!(!validate_spec(&spec, &cfg).is_empty());

        spec.permission_blocks[0].scope.object_id = None;
        spec.permission_blocks[0].scope.group_key = Some("west".to_string());
        assert!(!validate_spec(&spec, &cfg).is_empty());
    }

    #[test]
    fn object_group_hierarchy_cycle_detection_blocks_self_and_multi_hop_cycles() {
        let tid = Uuid::new_v4();
        let cfg = Config::for_tests();

        // Self-cycle
        let mut self_cycle = minimal_spec(Some(tid));
        self_cycle.object_groups[0].parent_key = Some("west".to_string());
        let items = validate_spec(&self_cycle, &cfg);
        assert!(items
            .iter()
            .any(|i| i.path.as_deref() == Some("$.object_groups[0].parent_key")));

        // 3-node cycle: a -> b -> c -> a
        let mut multi_cycle = minimal_spec(Some(tid));
        multi_cycle.object_groups = vec![
            AppObjectGroupSpec {
                key: "a".to_string(),
                id: None,
                name: "A".to_string(),
                description: None,
                parent_key: Some("b".to_string()),
                attributes: None,
            },
            AppObjectGroupSpec {
                key: "b".to_string(),
                id: None,
                name: "B".to_string(),
                description: None,
                parent_key: Some("c".to_string()),
                attributes: None,
            },
            AppObjectGroupSpec {
                key: "c".to_string(),
                id: None,
                name: "C".to_string(),
                description: None,
                parent_key: Some("a".to_string()),
                attributes: None,
            },
        ];
        let items = validate_spec(&multi_cycle, &cfg);
        assert_eq!(
            items
                .iter()
                .filter(|i| i.resource_kind == "object_group")
                .count(),
            3
        );
    }

    #[test]
    fn live_resources_validation_collects_failing_ids_and_count() {
        let schema = json!({
            "type": "object",
            "required": ["amount"],
            "properties": { "amount": { "type": "number" } }
        });
        let good = (Uuid::new_v4(), json!({ "amount": 42 }));
        let bad1 = (Uuid::new_v4(), json!({ "amount": "oops" }));
        let bad2 = (Uuid::new_v4(), json!({}));

        assert!(validate_live_resources_against_schema("deal", &schema, &[good.clone()]).is_none());

        let item = validate_live_resources_against_schema(
            "deal",
            &schema,
            &[good, bad1.clone(), bad2.clone()],
        )
        .expect("incompatible live resources");
        assert_eq!(item.action, PlanAction::BlockedIncompatible);
        assert_eq!(item.affected_count, Some(2));
        assert_eq!(item.sample_ids, vec![bad1.0, bad2.0]);
    }

    #[test]
    fn required_oidc_provider_secret_blocks_when_other_provider_exists() {
        let tid = Uuid::new_v4();
        let mut cfg = Config::for_tests();
        cfg.oidc_providers.push(crate::config::OidcProviderConfig {
            name: "google".to_string(),
            issuer: "https://accounts.google.com".to_string(),
            client_id: "google-client".to_string(),
            client_secret: "google-secret".to_string(),
            scopes: vec!["openid".to_string()],
        });

        let mut missing_spec = minimal_spec(Some(tid));
        missing_spec.secrets = vec![AppSecretRefSpec {
            key: "github".to_string(),
            kind: SecretRefKind::OidcProvider,
            env_var: Some("ATOM_TEST_APPSPEC_MISSING_OIDC_SECRET_98765".to_string()),
            description: None,
            required: true,
        }];
        let items = validate_spec(&missing_spec, &cfg);
        assert!(
            items.iter().any(|i| {
                i.resource_kind == "secret"
                    && i.key == "github"
                    && i.path.as_deref() == Some("$.secrets[0]")
            }),
            "expected missing required OIDC provider 'github' to block even when 'google' is configured, got: {items:?}"
        );

        let mut matching_spec = minimal_spec(Some(tid));
        matching_spec.secrets = vec![AppSecretRefSpec {
            key: "google".to_string(),
            kind: SecretRefKind::OidcProvider,
            env_var: None,
            description: None,
            required: true,
        }];
        let ok_items = validate_spec(&matching_spec, &cfg);
        assert!(
            ok_items.is_empty(),
            "expected matching OIDC provider to pass, got: {ok_items:?}"
        );
    }
}
