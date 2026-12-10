//! Atom's integration tests, built as one binary so they compile and link
//! once. Each module is a former test file. The DB-gated ones expect a freshly
//! migrated database, so CI runs each module on its own against a new one:
//! `cargo test --test it <module>:: -- --include-ignored --test-threads=1`.

mod common;

mod api_contract;
mod m10_graphql_profiles;
mod m11_graphql_primitives;
mod m12_graphql_identity;
mod m14_api_endpoints;
mod m15_signup;
mod m18_aliases;
mod m19_tenant_listing;
mod m1_schema;
mod m21_soft_delete;
mod m22_restore;
mod m23_authenticate_credential;
mod m24_invitation_errors;
mod m25_cache_invalidation;
mod m25_config_bootstrap;
mod m25_event_outbox;
mod m26_audit_event_publishing;
mod m27_config_managed_identity;
mod m27_live_amqp_delivery;
mod m28_amqp_mtls_local_principal;
mod m29_broker_auth_callout;
mod m29_callouts;
mod m29_pki_authorities;
mod m30_pki_ca_provisioning;
mod m31_entity_external_id;
mod m31_pki_certificate_profiles;
mod m32_pki_csr_issuance;
mod m33_pki_generated_issuance;
mod m34_pki_renewal;
mod m35_pki_revocation;
mod m36_pki_issuer_crls;
mod m37_pki_issuer_ocsp;
mod m38_pki_runtime_resolver_v2;
mod m39_pki_enrollment;
mod m40_pki_lifecycle_automation;
mod m41_pki_est;
mod m42_pki_pkcs11;
mod m43_pki_purge_after_revocation;
mod m44_list_sorting;
mod m47_config_managed_links;
mod m48_atomic_config_managed_rows;
mod m50_entity_mutation_authorization;
mod m50_protected_object_registry;
mod m51_refresh_tokens;
mod m51_self_profile_update;
mod m52_email_change;
mod m53_file_storage;
mod m55_graphql_error_contract;
mod m58_app_principals;
mod m59_app_list;
mod m5_bootstrap;
mod m60_app_grants;
mod m61_tenant_admins_one_fact;
mod m62_decisions;
mod m63_broker_app_topics;
mod m65_platform_roles;
mod m7_audit;
mod m9_profiles;
mod object_coordination;
mod sqlite_operations;
mod stateless_runtime;
