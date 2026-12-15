//! Counts calls to deprecated fields (`atom_deprecated_api_calls_total`), so
//! an operator sees what still uses Atom's retired generic APIs, and when
//! nothing does, before they are removed.

use std::sync::Arc;

use async_graphql::{
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextResolve, ResolveInfo},
    registry::MetaType,
    ServerResult, Value,
};

pub struct DeprecationExtensionFactory;

impl ExtensionFactory for DeprecationExtensionFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(DeprecationExtension)
    }
}

struct DeprecationExtension;

#[async_trait::async_trait]
impl Extension for DeprecationExtension {
    async fn resolve(
        &self,
        ctx: &ExtensionContext<'_>,
        info: ResolveInfo<'_>,
        next: NextResolve<'_>,
    ) -> ServerResult<Option<Value>> {
        if !info.is_for_introspection {
            let deprecated = match ctx.schema_env.registry.types.get(info.parent_type) {
                Some(MetaType::Object { fields, .. }) => fields
                    .get(info.name)
                    .is_some_and(|f| f.deprecation.is_deprecated()),
                _ => false,
            };
            if deprecated {
                let api = format!("{}.{}", info.parent_type, info.name);
                tracing::debug!(api, "deprecated API called");
                crate::metrics::record_deprecated_call(api);
            }
        }
        next.run(ctx, info).await
    }
}
