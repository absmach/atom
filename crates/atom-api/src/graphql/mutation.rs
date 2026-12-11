use async_graphql::MergedObject;

#[derive(MergedObject, Default)]
pub struct MutationRoot(
    super::auth::AuthMutation,
    super::tenants::TenantMutation,
    super::profiles::ProfileMutation,
    super::entities::EntityMutation,
    super::api_endpoints::ApiEndpointMutation,
    super::credentials::CredentialMutation,
    super::certificates::CertificateMutation,
    super::pki_authorities::AuthorityMutation,
    super::authz::AuthzMutation,
    super::platform::PlatformMutation,
    super::operations::OperationsMutation,
);

pub fn mutation_root() -> MutationRoot {
    MutationRoot::default()
}
