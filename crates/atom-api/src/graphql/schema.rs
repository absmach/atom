use async_graphql::{EmptySubscription, Schema};

use crate::state::AppState;

use super::{
    mutation::{mutation_root, MutationRoot},
    query::QueryRoot,
};

pub type AtomSchema = Schema<QueryRoot, MutationRoot, EmptySubscription>;

/// Deterministic GraphQL type-system contract used by the checked-in v1 SDL.
/// Runtime-only limits and extensions do not affect the schema shape.
pub fn schema_sdl() -> String {
    Schema::build(QueryRoot::default(), mutation_root(), EmptySubscription)
        .finish()
        .sdl()
}

pub fn build_schema(state: AppState) -> AtomSchema {
    let limits = state.config.graphql_limits;
    let builder = Schema::build(QueryRoot::default(), mutation_root(), EmptySubscription)
        .limit_depth(limits.max_depth)
        .limit_complexity(limits.max_complexity)
        .extension(super::deprecation_ext::DeprecationExtensionFactory)
        .extension(super::null_variables_ext::NullVariablesExtensionFactory)
        .data(state)
        .disable_suggestions();
    if limits.introspection_enabled {
        builder.finish()
    } else {
        builder.disable_introspection().finish()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use async_graphql::Request;
    use serde_json::Value;
    use sqlx::postgres::PgPoolOptions;
    use std::collections::BTreeSet;

    use crate::{
        config::Config,
        keys::{ActiveKeys, LoadedKey},
        state::AppState,
    };

    use super::{build_schema, schema_sdl};

    #[test]
    fn checked_in_graphql_schema_matches_runtime_types() {
        assert_eq!(
            format!("{}\n", schema_sdl()),
            include_str!("../../../../apidocs/graphql-schema.graphql"),
            "GraphQL schema drifted; run `cargo run --example export-graphql-schema -- \
             apidocs/graphql-schema.graphql` and review the API change"
        );
    }

    #[tokio::test]
    async fn health_query_returns_ok() {
        let schema = build_schema(test_state());

        let response = schema.execute(Request::new("{ health }")).await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        assert_eq!(
            response.data.into_json().unwrap(),
            serde_json::json!({"health": "ok"})
        );
    }

    #[tokio::test]
    async fn null_is_refused_for_a_variable_that_must_have_a_value() {
        let schema = build_schema(test_state());
        let send = |query: &str, operation: Option<&str>, variables: Value| {
            let mut request =
                Request::new(query).variables(async_graphql::Variables::from_json(variables));
            request.operation_name = operation.map(String::from);
            let response = schema.execute(request);
            async move { response.await.errors.into_iter().next().unwrap().message }
        };
        let id =
            |ty: &str| format!("query Of($id: {ty}) {{ memberships(entityId: $id) {{ total }} }}");
        let null = serde_json::json!({ "id": null });
        let refused = "Variable \"$id\" of type \"ID!\" must not be null.";

        assert_eq!(send(&id("ID!"), None, null.clone()).await, refused);
        let two = format!("{} query Other($id: ID) {{ health }}", id("ID!"));
        assert_eq!(send(&two, Some("Of"), null.clone()).await, refused);
        // A variable that may be null goes on to the resolver, which asks who it is.
        assert_eq!(send(&id("ID"), None, null).await, "missing authentication");
    }

    #[tokio::test]
    async fn protected_queries_require_authentication_before_db_access() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  entities {
                    total
                  }
                }
                "#,
            ))
            .await;

        assert!(!response.errors.is_empty());
        assert!(response.errors[0]
            .message
            .contains("missing authentication"));
    }

    #[tokio::test]
    async fn unsupported_login_kind_returns_clear_error() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                mutation {
                  login(input: {
                    identifier: "atom-admin",
                    secret: "change-me",
                    kind: "api_key"
                  }) {
                    token
                  }
                }
                "#,
            ))
            .await;

        assert!(!response.errors.is_empty());
        assert!(response.errors[0]
            .message
            .contains("unsupported credential kind: api_key"));
    }

    #[tokio::test]
    async fn login_response_exposes_email_verification_fields() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  __type(name: "LoginResponse") {
                    fields {
                      name
                    }
                  }
                }
                "#,
            ))
            .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("json data");
        let fields = field_names(&data["__type"]["fields"]);
        assert!(fields.contains("emailVerified"));
        assert!(fields.contains("verificationRequired"));
    }

    #[tokio::test]
    async fn tenant_invitation_exposes_invitee_name() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  __type(name: "TenantInvitation") {
                    fields {
                      name
                    }
                  }
                }
                "#,
            ))
            .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("json data");
        let fields = field_names(&data["__type"]["fields"]);
        assert!(fields.contains("inviteeName"));
    }

    #[tokio::test]
    async fn schema_exposes_generic_atom_operations_only() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  __schema {
                    queryType {
                      fields(includeDeprecated: true) {
                        name
                      }
                    }
                    mutationType {
                      fields(includeDeprecated: true) {
                        name
                      }
                    }
                  }
                }
                "#,
            ))
            .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("json data");
        let query_fields = field_names(&data["__schema"]["queryType"]["fields"]);
        let mutation_fields = field_names(&data["__schema"]["mutationType"]["fields"]);

        for name in [
            "health",
            "session",
            "tenants",
            "tenant",
            "entities",
            "entity",
            "apiEndpoints",
            "apiEndpoint",
            "apiEndpointExecutions",
            "credentials",
            "certificates",
            "certificate",
            "ownedEntities",
            "authorizedObjectIds",
            "auditLogs",
            "entityAuditLogs",
            "expiringCredentials",
            "systemStatus",
            "signingKeys",
        ] {
            assert!(query_fields.contains(name), "missing query field {name}");
        }

        for name in [
            "login",
            "logout",
            "refreshSession",
            "signup",
            "createTenant",
            "updateTenant",
            "deleteTenant",
            "enableTenant",
            "disableTenant",
            "freezeTenant",
            "addTenantMember",
            "removeTenantMember",
            "createEntity",
            "createApiEndpoint",
            "updateApiEndpoint",
            "enableApiEndpoint",
            "disableApiEndpoint",
            "createPassword",
            "createAccessToken",
            "replaceAccessTokenScopes",
            "revokeAccessToken",
            "createSharedKey",
            "revealSharedKey",
            "revokeCredential",
            "issueGeneratedCertificateV2",
            "issueCertificateFromCsrV2",
            "renewCertificateFromCsrV2",
            "renewGeneratedCertificateV2",
            "revokeCertificateV2",
            "revokeEntityCertificates",
            "addOwnership",
            "removeOwnership",
            "authzCheck",
            "authzExplain",
            "authzBulkCheck",
            "rotateSigningKeys",
        ] {
            assert!(
                mutation_fields.contains(name),
                "missing mutation field {name}"
            );
        }

        for name in [
            "apiTemplates",
            "apiTemplate",
            "capabilities",
            "capability",
            "policies",
            "policy",
            "roleCapabilities",
            "rolePolicies",
            "subjectRoleAssignments",
            "unprotectedResources",
            "resources",
            "groups",
            "group",
            "objectGroups",
            "principalGroups",
            "groupMembers",
            "entityGroups",
            "roles",
            "actionApplicability",
            "actionAssignmentRules",
            "permissionBlocks",
            "permissionBlock",
            "roleAssignments",
            "directPolicies",
            "orphanPolicies",
            "resource",
            "role",
            "actions",
            "action",
        ] {
            assert!(
                !query_fields.contains(name),
                "unexpected query field {name}"
            );
        }

        for name in [
            "createApiTemplate",
            "updateApiTemplate",
            "disableApiTemplate",
            "addRoleCapability",
            "removeRoleCapability",
            "addCompositeRoleChild",
            "removeCompositeRoleChild",
            "replaceCompositeRoleChildren",
            "assignRoleToEntity",
            "assignRoleToPrincipalGroup",
            "removeAssignment",
            "removeRoleAssignment",
            "createCapability",
            "deleteCapability",
            "createPolicy",
            "deletePolicy",
            "addEntityToObjectGroup",
            "removeEntityFromObjectGroup",
            "clearEntityObjectGroups",
            "createResource",
            "updateResource",
            "addResourceToObjectGroup",
            "removeResourceFromObjectGroup",
            "clearResourceObjectGroups",
            "deleteResource",
            "createGroup",
            "createObjectGroup",
            "createPrincipalGroup",
            "setObjectGroupParent",
            "removeObjectGroupParent",
            "deleteGroup",
            "addGroupMember",
            "removeGroupMember",
            "createRole",
            "deleteRole",
            "replaceRolePermissionBlocks",
            "createAction",
            "updateAction",
            "deleteAction",
            "addActionApplicability",
            "removeActionApplicability",
            "createActionAssignmentRule",
            "deleteActionAssignmentRule",
            "createPermissionBlock",
            "deletePermissionBlock",
            "createRoleAssignment",
            "deleteRoleAssignment",
            "createDirectPolicy",
            "deleteDirectPolicy",
        ] {
            assert!(
                !mutation_fields.contains(name),
                "unexpected mutation field {name}"
            );
        }

        for suffix in ["Domain", "Client", "Channel"] {
            let name = format!("create{suffix}");
            assert!(
                !query_fields.contains(&name),
                "unexpected query field {name}"
            );
            assert!(
                !mutation_fields.contains(&name),
                "unexpected mutation field {name}"
            );
        }
    }

    #[tokio::test]
    async fn api_endpoint_schema_is_self_contained() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  endpointType: __type(name: "ApiEndpoint") {
                    fields { name }
                  }
                  createInput: __type(name: "CreateApiEndpointInput") {
                    inputFields { name }
                  }
                  updateInput: __type(name: "UpdateApiEndpointInput") {
                    inputFields { name }
                  }
                  templateType: __type(name: "ApiTemplate") {
                    name
                  }
                }
                "#,
            ))
            .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("json data");
        let endpoint_fields = field_names(&data["endpointType"]["fields"]);
        assert!(endpoint_fields.contains("operationKind"));
        assert!(endpoint_fields.contains("graphql"));
        assert!(!endpoint_fields.contains("templateId"));

        let create_fields = field_names(&data["createInput"]["inputFields"]);
        assert!(create_fields.contains("operationKind"));
        assert!(create_fields.contains("graphql"));
        assert!(!create_fields.contains("templateId"));

        let update_fields = field_names(&data["updateInput"]["inputFields"]);
        assert!(update_fields.contains("operationKind"));
        assert!(update_fields.contains("graphql"));
        assert!(!update_fields.contains("templateId"));
        assert!(data["templateType"].is_null());
    }

    #[tokio::test]
    async fn schema_enum_values_match_atom_storage_values() {
        let schema = build_schema(test_state());

        let response = schema
            .execute(Request::new(
                r#"
                {
                  entityKind: __type(name: "EntityKind") { enumValues { name } }
                  entityStatus: __type(name: "EntityStatus") { enumValues { name } }
                  tenantStatus: __type(name: "TenantStatus") { enumValues { name } }
                  credentialKind: __type(name: "CredentialKind") { enumValues { name } }
                  auditOutcome: __type(name: "AuditOutcome") { enumValues { name } }
                }
                "#,
            ))
            .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("json data");

        assert_eq!(
            enum_names(&data, "entityKind"),
            set(&[
                "human",
                "device",
                "service",
                "workload",
                "application",
                "agent"
            ])
        );
        assert_eq!(
            enum_names(&data, "entityStatus"),
            set(&["active", "inactive", "suspended"])
        );
        assert_eq!(
            enum_names(&data, "tenantStatus"),
            set(&["active", "inactive", "frozen", "deleted"])
        );
        assert_eq!(
            enum_names(&data, "credentialKind"),
            set(&["password", "access_token", "certificate", "shared_key"])
        );
        assert_eq!(
            enum_names(&data, "auditOutcome"),
            set(&["allow", "deny", "error"])
        );
    }

    pub(crate) fn test_state() -> AppState {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://atom:atom@localhost/atom_test")
            .expect("create lazy test pool");
        let mut config = Config::for_tests();
        // These tests introspect the schema (__schema/__type), which is disabled
        // by default; turn it on for the test schema.
        config.graphql_limits.introspection_enabled = true;
        let primary = LoadedKey {
            kid: "test".into(),
            public_key_pem: String::new(),
            private_key_pem: String::new(),
            x_b64: String::new(),
            y_b64: String::new(),
        };
        AppState::new(
            pool,
            config,
            ActiveKeys {
                primary,
                standby: None,
            },
            None,
        )
    }

    fn field_names(value: &Value) -> BTreeSet<String> {
        value
            .as_array()
            .expect("field array")
            .iter()
            .map(|field| field["name"].as_str().expect("field name").to_string())
            .collect()
    }

    fn enum_names(data: &Value, type_name: &str) -> BTreeSet<String> {
        data[type_name]["enumValues"]
            .as_array()
            .expect("enum values")
            .iter()
            .map(|value| value["name"].as_str().expect("enum value name").to_string())
            .collect()
    }

    fn set(values: &[&str]) -> BTreeSet<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }
}
