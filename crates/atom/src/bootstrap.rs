//! Declarative startup bootstrap from a YAML configuration file.
//!
//! Standing up a fresh Atom deployment previously meant either setting a handful
//! of `*_SECRET` env vars or driving the API by hand to create the initial
//! tenants and entities. Neither is friendly for repeatable, reviewable
//! platform management.
//!
//! This module lets an operator describe the desired baseline in a single YAML
//! file (pointed to by `ATOM_BOOTSTRAP_FILE`). The file is loaded once at
//! startup, right after migrations, and applied **idempotently**: every record
//! is keyed on a stable identity, and an existing record is accepted only when
//! its normalized persisted semantics match the declaration exactly. Drift
//! fails startup rather than clobbering runtime data. It runs *alongside* the
//! env-var bootstrap, not instead of it.
//!
//! It provisions, in dependency order: tenants → entities (+ credentials) →
//! platform roles, and the apps that people sign in to. Who may do what is the app's Cedar rules, not data here.
//! Records may reference rows that already exist in the database (for example
//! the pre-seeded `admin` entity); foreign-key violations for genuinely missing
//! references abort startup.
//!
//! ## Example
//!
//! ```yaml
//! tenants:
//!   - id: 33333333-3333-3333-3333-333333333333
//!     name: factory
//!     alias: factory
//!
//! entities:
//!   - id: 22222222-2222-2222-2222-222222222222
//!     kind: device
//!     name: gateway-01
//!     tenant_id: 33333333-3333-3333-3333-333333333333
//!     credentials:
//!       - kind: shared_key
//!         key: a-strong-device-secret
//!
//! platform_roles:
//!   - principal_id: 00000000-0000-0000-0000-000000000001
//!     role: atom-admin
//!
//! oauth_clients:
//!   - client_id: factory-cli
//!     name: Factory's command line
//!     redirect_uris: [http://127.0.0.1/callback]
//! ```

mod storage;

use std::collections::HashSet;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::config::SigningKeyConfig;
use crate::db::{Database, DbTransaction};
use crate::identity;
use crate::models::alias::validate_alias_opt;
use crate::models::enums::{
    CredentialKind, CredentialStatus, EntityKind, EntityStatus, TenantStatus,
};
use crate::models::token::CreateSharedKey;

/// Sentinel written to `managed_by` columns for rows provisioned from a
/// bootstrap file. Mutation endpoints refuse to touch rows carrying this tag.
pub const MANAGED_BY_CONFIG: &str = "config";

/// Root of the bootstrap document. Every section is optional.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootstrapConfig {
    #[serde(default)]
    pub tenants: Vec<BootstrapTenant>,
    #[serde(default)]
    pub entities: Vec<BootstrapEntity>,
    /// Roles callers hold outside any tenant (`atom-admin`), which the app's
    /// rules name as `context.platform_roles`.
    #[serde(default)]
    pub platform_roles: Vec<BootstrapPlatformRole>,
    /// Apps that people sign in to with their account here, or let work for
    /// them.
    #[serde(default)]
    pub oauth_clients: Vec<BootstrapOauthClient>,
}

/// A tenant (domain). `None` `tenant_id` on other records means platform scope.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootstrapTenant {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub attributes: Option<Value>,
    #[serde(default)]
    pub status: TenantStatus,
}

/// An entity, together with its credentials.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootstrapEntity {
    /// Stable UUID — the key we upsert on. Use the well-known seed UUIDs to
    /// attach credentials to the pre-seeded `admin`/`example-service` entities.
    pub id: Uuid,
    pub kind: EntityKind,
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub status: EntityStatus,
    #[serde(default)]
    pub attributes: Option<Value>,
    /// Owning tenant. `None` places the entity at platform scope.
    #[serde(default)]
    pub tenant_id: Option<Uuid>,
    #[serde(default)]
    pub credentials: Vec<BootstrapCredential>,
}

/// A credential to ensure exists for an entity. The secret material is declared
/// inline, exactly like the existing `ADMIN_SECRET` env var — protect the file
/// accordingly (mount it as a secret, keep it out of version control).
// `deny_unknown_fields` is intentionally omitted: serde does not support it on
// internally tagged enums (it would reject the `kind` discriminant itself).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BootstrapCredential {
    /// A password credential. Validated against the configured strength policy.
    Password { secret: String },
    /// A retrievable machine shared key. Only valid for non-human entities. The
    /// key must be supplied explicitly so bootstrap stays deterministic (an
    /// auto-generated key would be lost, never surfaced to the operator).
    SharedKey {
        key: String,
        #[serde(default)]
        description: Option<String>,
    },
    /// A pre-provisioned unscoped access token (`atom_<id_hex>_<secret_hex>`).
    /// The operator generates the token once (e.g. from `openssl rand`) and
    /// splices the same value into both this YAML *and* the env file consumed
    /// by downstream services — so `docker compose up` needs no round-trip
    /// between an atom-bootstrap init container and services waiting on it.
    /// The credential row is stamped `managed_by='config'`, so the API refuses
    /// to mutate or revoke it. List/read responses still expose its non-secret
    /// metadata and the managed marker so clients can present it as read-only.
    AccessToken {
        /// Full `atom_<id_hex>_<secret_hex>` token string.
        token: String,
        /// Human label for the token, surfaced in audit logs.
        name: String,
        #[serde(default)]
        description: Option<String>,
    },
}

/// A role a caller holds outside any tenant.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootstrapPlatformRole {
    pub principal_id: Uuid,
    /// Lowercase letters, digits, `_` and `-`, starting with a letter.
    pub role: String,
}

/// An app that signs people in with Atom. It gets no secret, so this is for
/// one that could not keep it: on a person's computer or phone, or in a browser.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootstrapOauthClient {
    /// What the app calls itself in its requests. Lowercase letters, digits,
    /// `-` and `_`, starting with a letter.
    pub client_id: String,
    /// What people see when it asks them.
    pub name: String,
    /// Where it may send them back to. The port of one on this machine does
    /// not count.
    pub redirect_uris: Vec<String>,
}

impl BootstrapConfig {
    /// Structural validation performed before touching the database, so a
    /// malformed file aborts startup with a clear message instead of a partial,
    /// half-applied bootstrap.
    pub fn validate(&self) -> Result<()> {
        unique_ids(self.tenants.iter().map(|t| t.id), "tenant")?;
        unique_ids(self.entities.iter().map(|e| e.id), "entity")?;

        for tenant in &self.tenants {
            if tenant.name.trim().is_empty() {
                bail!("bootstrap tenant {} has an empty name", tenant.id);
            }
            check_object_attributes(&tenant.attributes, "tenant", tenant.id)?;
            // A tenant is the app's tenant model: it keeps no tags or
            // attributes, so a configuration that sets them is refused
            // rather than silently dropped.
            let has_attributes = tenant
                .attributes
                .as_ref()
                .is_some_and(|a| a.as_object().is_none_or(|o| !o.is_empty()));
            if !tenant.tags.is_empty() || has_attributes {
                bail!(
                    "bootstrap tenant {} sets tags or attributes, which tenants no longer keep: declare fields on the app's tenant model instead",
                    tenant.id
                );
            }
        }
        for entity in &self.entities {
            entity.validate()?;
        }
        Ok(())
    }
}

impl BootstrapEntity {
    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            bail!("bootstrap entity {} has an empty name", self.id);
        }
        check_object_attributes(&self.attributes, "entity", self.id)?;
        // Not refused, as a tenant's are: configurations of running
        // deployments set them, and Atom would not start.
        if let Err(err) = crate::models::attributes::refuse_unkept(
            self.attributes.as_ref(),
            &[crate::models::attributes::EMAIL],
            "this caller's model",
        ) {
            tracing::warn!(entity_id = %self.id, "bootstrap entity: {err}");
        }

        let mut passwords = 0;
        let mut shared_keys = 0;
        let mut access_tokens = HashSet::new();
        for cred in &self.credentials {
            match cred {
                BootstrapCredential::Password { .. } => passwords += 1,
                BootstrapCredential::SharedKey { .. } => {
                    shared_keys += 1;
                    if !CredentialKind::SharedKey.allowed_for(&self.kind) {
                        bail!(
                            "bootstrap entity {} is a human; shared keys are only valid for machine entities",
                            self.id
                        );
                    }
                }
                BootstrapCredential::AccessToken { token, name, .. } => {
                    if name.trim().is_empty() {
                        bail!(
                            "bootstrap entity {} declares an access token with an empty name",
                            self.id
                        );
                    }
                    let (cred_id, _) = crate::auth::parse_api_key(token.trim()).ok_or_else(
                        || anyhow!(
                            "bootstrap entity {} declares an access token that is not a valid atom_<id>_<secret> string",
                            self.id
                        ),
                    )?;
                    if !access_tokens.insert(cred_id) {
                        bail!(
                            "bootstrap entity {} declares more than one access token with credential id {cred_id}",
                            self.id
                        );
                    }
                }
            }
        }
        if passwords > 1 {
            bail!(
                "bootstrap entity {} declares more than one password credential",
                self.id
            );
        }
        if shared_keys > 1 {
            bail!(
                "bootstrap entity {} declares more than one shared_key credential",
                self.id
            );
        }
        Ok(())
    }
}

fn unique_ids(ids: impl Iterator<Item = Uuid>, label: &str) -> Result<()> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            bail!("duplicate bootstrap {label} id {id}");
        }
    }
    Ok(())
}

fn check_object_attributes(attributes: &Option<Value>, label: &str, id: Uuid) -> Result<()> {
    if let Some(attrs) = attributes {
        if !attrs.is_object() {
            bail!("bootstrap {label} {id} attributes must be a JSON object");
        }
    }
    Ok(())
}

/// Read and parse a bootstrap file, validating its structure.
pub async fn load(path: &Path) -> Result<BootstrapConfig> {
    let contents = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read bootstrap file {}", path.display()))?;
    parse(&contents).with_context(|| format!("invalid bootstrap file {}", path.display()))
}

fn parse(contents: &str) -> Result<BootstrapConfig> {
    let cfg: BootstrapConfig = serde_yaml::from_str(contents).context("failed to parse YAML")?;
    cfg.validate()?;
    Ok(cfg)
}

/// Generates the structural JSON Schema frozen as
/// `api/v1/bootstrap.schema.json`.
pub fn v1_json_schema() -> Result<Value> {
    serde_json::to_value(schemars::schema_for!(BootstrapConfig))
        .context("failed to serialize the bootstrap v1 JSON Schema")
}

/// Have the services that run the app's jobs and hooks, each with its platform
/// role, and the times of the jobs that come again. The services have no credentials, and
/// the API changes none of them.
pub async fn prepare_jobs(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    app: &atom_app::App,
) -> Result<()> {
    let hooks = app.hooks().iter().map(|hook| &hook.role);
    // Who takes the others is an account of the app's own.
    let runs = app.jobs().iter().filter(|job| job.run.is_some());
    let roles: std::collections::BTreeSet<_> = runs.map(|job| &job.role).chain(hooks).collect();
    let account = |role: &String| BootstrapEntity {
        id: atom_app::jobs::account(role),
        kind: EntityKind::Service,
        name: format!("Atom, as {role}"),
        alias: None,
        status: EntityStatus::Active,
        attributes: None,
        tenant_id: None,
        credentials: Vec::new(),
    };
    let held = |role: &String| BootstrapPlatformRole {
        principal_id: atom_app::jobs::account(role),
        role: role.clone(),
    };
    if !roles.is_empty() {
        let services = BootstrapConfig {
            entities: roles.iter().map(|role| account(role)).collect(),
            platform_roles: roles.iter().map(|role| held(role)).collect(),
            ..BootstrapConfig::default()
        };
        apply(pool, signing_keys, &services)
            .await
            .context("the services of the app's jobs and hooks")?;
    }
    app.set_clocks(pool)
        .await
        .context("the times of the app's jobs")
}

/// Apply the bootstrap config against the database, in dependency order.
/// Idempotent.
pub async fn apply(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    cfg: &BootstrapConfig,
) -> Result<()> {
    cfg.validate()?;
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin bootstrap transaction")?;
    storage::lock_bootstrap(&mut tx, "atom:config-bootstrap:v1")
        .await
        .context("failed to acquire bootstrap advisory lock")?;
    storage::lock_configuration_tables(&mut tx)
        .await
        .context("failed to acquire bootstrap write barrier")?;

    match apply_in_tx(&mut tx, signing_keys, cfg).await {
        Ok(()) => tx
            .commit()
            .await
            .context("failed to commit bootstrap transaction"),
        Err(err) => match tx.rollback().await {
            Ok(()) => Err(err),
            Err(rollback_err) => {
                Err(err.context(format!("bootstrap rollback also failed: {rollback_err}")))
            }
        },
    }
}

/// The platform role, held by its caller and provisioned by the bootstrap
/// file: one already held is claimed for the file.
async fn ensure_platform_role(
    tx: &mut DbTransaction<'_>,
    role: &BootstrapPlatformRole,
) -> Result<()> {
    if !crate::platform_roles::valid_role(&role.role) {
        bail!(
            "bootstrap platform role {:?} is not lowercase letters, digits, `_` and `-`",
            role.role
        );
    }
    if !crate::platform_roles::grant_in_tx(
        tx,
        role.principal_id,
        &role.role,
        Some(MANAGED_BY_CONFIG),
    )
    .await?
    {
        crate::platform_roles::claim_in_tx(tx, role.principal_id, &role.role, MANAGED_BY_CONFIG)
            .await?;
    }
    Ok(())
}

async fn apply_in_tx(
    tx: &mut DbTransaction<'_>,
    signing_keys: &SigningKeyConfig,
    cfg: &BootstrapConfig,
) -> Result<()> {
    for tenant in &cfg.tenants {
        ensure_tenant(tx, tenant).await?;
    }
    for entity in &cfg.entities {
        ensure_entity(tx, entity).await?;
        for cred in &entity.credentials {
            ensure_credential(tx, signing_keys, entity, cred).await?;
        }
    }
    for role in &cfg.platform_roles {
        ensure_platform_role(tx, role).await?;
    }
    for app in &cfg.oauth_clients {
        let declared =
            crate::oauth::clients::declare_in_tx(tx, &app.client_id, &app.name, &app.redirect_uris);
        declared
            .await
            .map_err(|e| anyhow!("bootstrap oauth client {:?}: {e}", app.client_id))?;
    }
    Ok(())
}

async fn ensure_tenant(tx: &mut DbTransaction<'_>, tenant: &BootstrapTenant) -> Result<()> {
    let alias = validate_alias_opt(tenant.alias.clone())
        .map_err(|e| anyhow!("bootstrap tenant {}: {e}", tenant.id))?;
    let attributes = tenant
        .attributes
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));

    let result = storage::insert_tenant(
        tx,
        tenant.id,
        &tenant.name,
        &alias,
        &tenant.status,
        &tenant.tags,
        &attributes,
        MANAGED_BY_CONFIG,
    )
    .await
    .with_context(|| format!("failed to insert bootstrap tenant {}", tenant.id))?;

    let matches: Option<bool> = storage::tenant_matches(
        tx,
        tenant.id,
        &tenant.name,
        &alias,
        &tenant.status,
        &tenant.tags,
        &attributes,
    )
    .await
    .with_context(|| format!("failed to compare bootstrap tenant {}", tenant.id))?;
    if matches != Some(true) {
        bail!(
            "bootstrap tenant {} exists with different semantics or disappeared during reconciliation",
            tenant.id
        );
    }

    let stamped = storage::stamp_tenant(tx, tenant.id, MANAGED_BY_CONFIG)
        .await
        .with_context(|| format!("failed to stamp bootstrap tenant {}", tenant.id))?;
    if stamped != 1 {
        bail!(
            "bootstrap tenant {} disappeared before it could be stamped",
            tenant.id
        );
    }
    let _ = result;
    Ok(())
}

/// Create the entity if its UUID is not already present. An existing row must
/// match the declaration exactly; it is never silently overwritten or claimed
/// after runtime drift. The row is stamped `managed_by='config'` so
/// update/delete/restore endpoints refuse to touch it via the API.
async fn ensure_entity(tx: &mut DbTransaction<'_>, entity: &BootstrapEntity) -> Result<()> {
    let alias = validate_alias_opt(entity.alias.clone())
        .map_err(|e| anyhow!("bootstrap entity {}: {e}", entity.id))?;
    let attributes = entity
        .attributes
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));

    let persisted_tenant_id: Option<Option<Uuid>> = storage::entity_tenant(tx, entity.id)
        .await
        .with_context(|| format!("failed to inspect bootstrap entity {} tenant", entity.id))?;
    let mut tenant_ids = vec![entity.tenant_id];
    tenant_ids.extend(persisted_tenant_id);
    crate::tenants::repo::lock_tenant_rows_in_order(tx, &tenant_ids)
        .await
        .map_err(|e| anyhow!("bootstrap entity {} tenant lock: {e}", entity.id))?;
    let result = storage::insert_entity(
        tx,
        entity.id,
        &entity.kind,
        &entity.name,
        &alias,
        entity.tenant_id,
        &entity.status,
        &attributes,
        MANAGED_BY_CONFIG,
    )
    .await
    .with_context(|| format!("failed to insert bootstrap entity {}", entity.id))?;

    // A re-run never overwrites the entity row. Synchronize from the persisted
    // kind/attributes rather than from the YAML so claiming an existing row
    // cannot silently change its login identity.
    let persisted = storage::entity_state(
        tx,
        entity.id,
        &entity.kind,
        &entity.name,
        &alias,
        entity.tenant_id,
        &entity.status,
        &attributes,
    )
    .await
    .with_context(|| format!("failed to compare bootstrap entity {}", entity.id))?
    .ok_or_else(|| {
        anyhow!(
            "bootstrap entity {} disappeared during reconciliation",
            entity.id
        )
    })?;
    let matches: bool = persisted.matches;
    if !matches {
        bail!(
            "bootstrap entity {} exists with different semantics",
            entity.id
        );
    }
    let persisted_kind: EntityKind = persisted.kind.clone();
    let persisted_attributes: Value = persisted.attributes.clone();
    identity::repo::sync_entity_email_from_attrs_in_tx(
        tx,
        entity.id,
        &persisted_kind,
        &persisted_attributes,
    )
    .await
    .map_err(|e| anyhow!("bootstrap entity {} email: {e}", entity.id))?;

    // Stamp even when the row already existed, so an entity created earlier via
    // the API becomes protected once it appears in the bootstrap file. The
    // entity and canonical email changes commit atomically.
    let stamped = storage::stamp_entity(tx, entity.id, MANAGED_BY_CONFIG)
        .await
        .with_context(|| format!("failed to stamp bootstrap entity {}", entity.id))?;
    if stamped != 1 {
        bail!(
            "bootstrap entity {} disappeared before it could be stamped",
            entity.id
        );
    }
    let _ = result;
    Ok(())
}

/// Create or exactly reconcile a configured credential. Existing active rows
/// must securely verify the declared material and metadata; bootstrap never
/// picks an arbitrary credential or overwrites drift.
async fn ensure_credential(
    tx: &mut DbTransaction<'_>,
    signing_keys: &SigningKeyConfig,
    entity: &BootstrapEntity,
    cred: &BootstrapCredential,
) -> Result<()> {
    match cred {
        BootstrapCredential::Password { secret } => {
            if identity::repo::lock_active_entity(tx, entity.id)
                .await
                .map_err(|e| anyhow!("bootstrap password for entity {}: {e}", entity.id))?
                .is_none()
            {
                bail!("bootstrap password entity {} is not active", entity.id);
            }
            let rows =
                storage::password_credentials(tx, entity.id, CredentialKind::Password).await?;
            let matches = rows
                .iter()
                .filter(|row| {
                    let hash = row.secret_hash.clone();
                    let metadata = &row.metadata;
                    let scoped = row.scoped;
                    let expires = row.expires_at;
                    hash.as_deref().is_some_and(|hash| {
                        identity::service::verify_secret(secret.as_bytes(), hash)
                    }) && metadata == &serde_json::json!({})
                        && !scoped
                        && expires.is_none()
                })
                .collect::<Vec<_>>();
            let credential_id = if rows.is_empty() {
                identity::service::create_password_in_tx(tx, entity.id, secret)
                    .await
                    .map_err(|e| anyhow!("bootstrap password for entity {}: {e}", entity.id))?
            } else if rows.len() == 1 && matches.len() == 1 {
                matches[0].id
            } else {
                bail!(
                    "bootstrap password for entity {} does not exactly match its active credential",
                    entity.id
                );
            };
            stamp_managed_credential_in_tx(tx, credential_id).await?;
        }
        BootstrapCredential::SharedKey { key, description } => {
            if identity::repo::lock_active_entity(tx, entity.id)
                .await
                .map_err(|e| anyhow!("bootstrap shared key for entity {}: {e}", entity.id))?
                .is_none()
            {
                bail!("bootstrap shared-key entity {} is not active", entity.id);
            }
            let metadata = serde_json::json!({ "description": description });
            let rows =
                storage::shared_key_credentials(tx, entity.id, CredentialKind::SharedKey).await?;
            let matches = rows
                .iter()
                .filter(|row| {
                    let hash = row.secret_hash.clone();
                    let lookup_hash = row.secret_lookup_hash.clone();
                    let lookup_matches = match lookup_hash.as_deref() {
                        Some(stored) => {
                            signing_keys.key_encryption_key.as_ref().is_some_and(|kek| {
                                crate::crypto::hmac_sha256_verify(
                                    kek.expose(),
                                    key.as_bytes(),
                                    stored,
                                )
                            })
                        }
                        // Compatibility with rows created before the keyed
                        // lookup digest was introduced. Runtime
                        // authentication has the same Argon2 fallback.
                        None => true,
                    };
                    hash.as_deref()
                        .is_some_and(|hash| identity::service::verify_secret(key.as_bytes(), hash))
                        && lookup_matches
                        && row.metadata == metadata
                        && !row.scoped
                        && row.expires_at.is_none()
                })
                .collect::<Vec<_>>();
            let credential_id = if rows.is_empty() {
                identity::service::create_shared_key_in_tx(
                    tx,
                    signing_keys,
                    entity.id,
                    CreateSharedKey {
                        expires_at: None,
                        description: description.clone(),
                        key: Some(key.clone()),
                    },
                )
                .await
                .map_err(|e| anyhow!("bootstrap shared key for entity {}: {e}", entity.id))?
                .credential_id
            } else if rows.len() == 1 && matches.len() == 1 {
                matches[0].id
            } else {
                bail!("bootstrap shared key for entity {} does not exactly match its active credential", entity.id);
            };
            stamp_managed_credential_in_tx(tx, credential_id).await?;
        }
        BootstrapCredential::AccessToken {
            token,
            name,
            description,
        } => {
            ensure_bootstrap_access_token(tx, signing_keys, entity, token, name, description)
                .await?;
        }
    }
    Ok(())
}

/// Stamp every active credential of the given kind on the entity as
/// config-managed. Used for Password and SharedKey where the shared identity
/// service creates the row without a `managed_by` opinion.
async fn stamp_managed_credential_in_tx(
    tx: &mut DbTransaction<'_>,
    credential_id: Uuid,
) -> Result<()> {
    let stamped = storage::stamp_credential(tx, credential_id, MANAGED_BY_CONFIG)
        .await
        .with_context(|| format!("failed to stamp bootstrap credential {credential_id}"))?;
    if stamped != 1 {
        bail!("bootstrap credential {credential_id} disappeared before it could be stamped");
    }
    Ok(())
}

/// Provision an unscoped access token from operator-supplied material. Parses
/// the full `atom_<id>_<secret>` string (same format `make_api_key` emits),
/// then inserts the credential row directly — no ceiling, no expiry. Idempotent
/// on the credential id.
async fn ensure_bootstrap_access_token(
    tx: &mut DbTransaction<'_>,
    signing_keys: &SigningKeyConfig,
    entity: &BootstrapEntity,
    token: &str,
    name: &str,
    description: &Option<String>,
) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        bail!(
            "bootstrap access token for entity {} has an empty name",
            entity.id
        );
    }
    let (cred_id, secret_bytes) = crate::auth::parse_api_key(token.trim()).ok_or_else(|| {
        anyhow!(
            "bootstrap access token for entity {} is not a valid atom_<id>_<secret> string",
            entity.id
        )
    })?;

    let identifier = token.trim().chars().take(13).collect::<String>();
    let metadata = serde_json::json!({ "name": name, "description": description });
    // Verifier layout mirrors `identity::access_tokens::create_access_token`:
    // keyed HMAC-SHA256 under the deployment KEK when present, argon2 fallback
    // otherwise. Same lookup semantics as API-minted tokens.
    let (secret_hash, secret_lookup_hash) = match signing_keys.key_encryption_key.as_ref() {
        Some(kek) => (
            None::<String>,
            Some(crate::crypto::hmac_sha256(kek.expose(), &secret_bytes)),
        ),
        None => (
            Some(
                identity::service::hash_secret(&secret_bytes)
                    .map_err(|e| anyhow!("bootstrap access token hash for {}: {e}", entity.id))?,
            ),
            None,
        ),
    };
    if identity::repo::lock_active_entity(tx, entity.id)
        .await
        .map_err(|e| anyhow!("bootstrap access token for entity {}: {e}", entity.id))?
        .is_none()
    {
        bail!("bootstrap access-token entity {} is not active", entity.id);
    }

    let inserted = storage::insert_access_token(
        tx,
        cred_id,
        entity.id,
        CredentialKind::AccessToken,
        &identifier,
        secret_hash,
        secret_lookup_hash,
        &metadata,
        MANAGED_BY_CONFIG,
    )
    .await
    .with_context(|| format!("failed to insert bootstrap access token {cred_id}"))?;

    let row = storage::access_token_state(tx, cred_id)
        .await
        .with_context(|| format!("failed to reconcile bootstrap access token {cred_id}"))?;
    let owner: Uuid = row.entity_id;
    let kind: CredentialKind = row.kind;
    let status: CredentialStatus = row.status.clone();
    let persisted_identifier: Option<String> = row.identifier.clone();
    let persisted_secret_hash: Option<String> = row.secret_hash.clone();
    let persisted_lookup_hash: Option<Vec<u8>> = row.secret_lookup_hash.clone();
    let scoped: bool = row.scoped;
    let no_expiry: bool = row.no_expiry;
    let persisted_metadata: Value = row.metadata.clone();
    let verifier_matches = match (
        persisted_lookup_hash.as_deref(),
        persisted_secret_hash.as_deref(),
    ) {
        (Some(stored), None) => signing_keys.key_encryption_key.as_ref().is_some_and(|kek| {
            crate::crypto::hmac_sha256_verify(kek.expose(), &secret_bytes, stored)
        }),
        (None, Some(stored)) => identity::service::verify_secret(&secret_bytes, stored),
        _ => false,
    };
    if owner != entity.id
        || kind != CredentialKind::AccessToken
        || status != CredentialStatus::Active
        || persisted_identifier.as_deref() != Some(identifier.as_str())
        || scoped
        || !no_expiry
        || persisted_metadata != metadata
        || !verifier_matches
    {
        bail!(
            "bootstrap access token credential {cred_id} exists with different owner, kind, status, name, verifier, or token semantics"
        );
    }
    storage::stamp_access_token(tx, cred_id, MANAGED_BY_CONFIG)
        .await
        .with_context(|| format!("failed to stamp bootstrap access token {cred_id}"))?;
    let _ = inserted;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct EntityState {
    kind: EntityKind,
    attributes: Value,
    matches: bool,
}

#[derive(sqlx::FromRow)]
struct PasswordState {
    id: Uuid,
    secret_hash: Option<String>,
    metadata: Value,
    scoped: bool,
    expires_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct SharedKeyState {
    id: Uuid,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    metadata: Value,
    scoped: bool,
    expires_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct AccessTokenState {
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
    identifier: Option<String>,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    scoped: bool,
    no_expiry: bool,
    metadata: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entities_with_credentials() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    attributes:
      role: admin
    credentials:
      - kind: password
        secret: change-me-please
  - id: 11111111-1111-1111-1111-111111111111
    kind: service
    name: ingest
    alias: ingest-svc
    credentials:
      - kind: shared_key
        key: super-secret-key
        description: ingest pipeline
"#;
        let cfg = parse(yaml).expect("parse");
        assert_eq!(cfg.entities.len(), 2);

        let admin = &cfg.entities[0];
        assert_eq!(admin.kind, EntityKind::Human);
        assert_eq!(admin.status, EntityStatus::Active);
        assert_eq!(
            admin.credentials,
            vec![BootstrapCredential::Password {
                secret: "change-me-please".to_string()
            }]
        );

        let svc = &cfg.entities[1];
        assert_eq!(svc.kind, EntityKind::Service);
        assert_eq!(svc.alias.as_deref(), Some("ingest-svc"));
        assert_eq!(
            svc.credentials,
            vec![BootstrapCredential::SharedKey {
                key: "super-secret-key".to_string(),
                description: Some("ingest pipeline".to_string()),
            }]
        );
    }

    #[test]
    fn empty_document_is_valid_and_empty() {
        let cfg = parse("{}").expect("parse");
        assert!(cfg.entities.is_empty());
        assert!(cfg.tenants.is_empty());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    typo_field: oops
"#;
        assert!(parse(yaml).is_err(), "unknown field should be rejected");
    }

    #[test]
    fn duplicate_entity_ids_are_rejected() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin-two
"#;
        let err = parse(yaml).expect_err("duplicate ids");
        assert!(err.to_string().contains("duplicate bootstrap entity id"));
    }

    #[test]
    fn shared_key_on_human_is_rejected() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    credentials:
      - kind: shared_key
        key: nope
"#;
        let err = parse(yaml).expect_err("human shared key");
        assert!(err.to_string().contains("shared keys are only valid"));
    }

    #[test]
    fn multiple_passwords_per_entity_are_rejected() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    credentials:
      - kind: password
        secret: one-secret
      - kind: password
        secret: two-secret
"#;
        let err = parse(yaml).expect_err("two passwords");
        assert!(err.to_string().contains("more than one password"));
    }

    #[test]
    fn non_object_attributes_are_rejected() {
        let yaml = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    attributes: "not-an-object"
"#;
        let err = parse(yaml).expect_err("scalar attributes");
        assert!(err.to_string().contains("must be a JSON object"));
    }

    #[test]
    fn duplicate_tenant_ids_are_rejected() {
        let yaml = r#"
tenants:
  - id: 33333333-3333-3333-3333-333333333333
    name: one
  - id: 33333333-3333-3333-3333-333333333333
    name: two
"#;
        let err = parse(yaml).expect_err("duplicate tenant ids");
        assert!(err.to_string().contains("duplicate bootstrap tenant id"));
    }

    #[test]
    fn generated_v1_schema_matches_the_frozen_artifact() {
        let generated = v1_json_schema().expect("generate bootstrap schema");
        let committed: Value =
            serde_json::from_str(include_str!("../../../api/v1/bootstrap.schema.json"))
                .expect("committed bootstrap schema");
        assert_eq!(generated, committed);
    }

    #[test]
    fn example_and_unknown_field_policy_match_the_v1_schema() {
        let schema: Value =
            serde_json::from_str(include_str!("../../../api/v1/bootstrap.schema.json"))
                .expect("committed bootstrap schema");
        let compiled = jsonschema::JSONSchema::compile(&schema).expect("compile bootstrap schema");

        let example_yaml = include_str!("../../../config/examples/bootstrap.yaml");
        parse(example_yaml).expect("example must satisfy runtime validation");
        let example: Value = serde_yaml::from_str(example_yaml).expect("example YAML");
        assert!(
            compiled.is_valid(&example),
            "example must satisfy the frozen structural schema"
        );

        // Serde intentionally cannot use deny_unknown_fields on this internally
        // tagged enum. The generated schema mirrors that compatibility surface:
        // unknown credential fields are accepted by both validators.
        let credential_extra = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    credentials:
      - kind: password
        secret: change-me-please
        extension_field: retained-for-v1-compatibility
"#;
        parse(credential_extra).expect("runtime accepts credential extension fields");
        let credential_extra: Value =
            serde_yaml::from_str(credential_extra).expect("credential extension YAML");
        assert!(compiled.is_valid(&credential_extra));

        let entity_extra = r#"
entities:
  - id: 00000000-0000-0000-0000-000000000001
    kind: human
    name: admin
    extension_field: rejected
"#;
        assert!(parse(entity_extra).is_err());
        let entity_extra: Value =
            serde_yaml::from_str(entity_extra).expect("entity extension YAML");
        assert!(!compiled.is_valid(&entity_extra));
    }
}
