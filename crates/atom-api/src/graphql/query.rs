use async_graphql::MergedObject;

#[derive(MergedObject, Default)]
pub struct QueryRoot(
    super::object_changes::ObjectChangesQuery,
    super::auth::AuthQuery,
    super::tenants::TenantQuery,
    super::profiles::ProfileQuery,
    super::entities::EntityQuery,
    super::api_endpoints::ApiEndpointQuery,
    super::credentials::CredentialQuery,
    super::certificates::CertificateQuery,
    super::pki_authorities::AuthorityQuery,
    super::authz::AuthzQuery,
    super::admin::AdminQuery,
    super::platform::PlatformQuery,
    super::operations::OperationsQuery,
);
