use async_graphql::MergedObject;

#[derive(MergedObject, Default)]
pub struct MutationRoot(
    super::auth::AuthMutation,
    super::tenants::TenantMutation,
    super::entities::EntityMutation,
    super::credentials::CredentialMutation,
    super::certificates::CertificateMutation,
    super::pki_authorities::AuthorityMutation,
    super::authz::AuthzMutation,
    super::platform::PlatformMutation,
    super::operations::OperationsMutation,
    super::oauth::OauthMutation,
);

pub fn mutation_root() -> MutationRoot {
    MutationRoot::default()
}
