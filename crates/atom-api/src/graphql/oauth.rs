use async_graphql::{Context, InputObject, Object, Result, SimpleObject, ID};

use crate::state::AppState;
use atom_domain::oauth::clients::{
    self, ClientChange, ClientSummary, ListClients, NewClient, RegisteredClient,
};

use super::{
    auth::{gql_error, require_auth},
    types::parse_id,
};

#[derive(Default)]
pub struct OauthQuery;

#[derive(Default)]
pub struct OauthMutation;

/// An app that may ask people for access to their account.
#[derive(SimpleObject)]
#[graphql(name = "OauthClient")]
pub struct GqlOauthClient {
    pub id: ID,
    /// What the app calls itself in its requests, as `client_id`.
    pub client_id: String,
    pub name: String,
    /// Where people are sent back to.
    pub redirect_uris: Vec<String>,
    /// Whether the app has a secret.
    pub confidential: bool,
    /// Whether the app described itself in a document at `clientId`, and nobody
    /// registered it.
    pub from_document: bool,
    /// How many people are connected to the app.
    pub people: i64,
    pub created_at: String,
}

#[derive(SimpleObject)]
#[graphql(name = "OauthClientList")]
pub struct GqlOauthClientList {
    pub items: Vec<GqlOauthClient>,
    pub total: i64,
}

#[derive(SimpleObject)]
#[graphql(name = "RegisteredOauthClient")]
pub struct GqlRegisteredOauthClient {
    pub client: GqlOauthClient,
    /// The app's secret, shown this once. None for an app that cannot keep one.
    pub client_secret: Option<String>,
}

#[derive(InputObject)]
pub struct CreateOauthClientInput {
    pub name: String,
    pub redirect_uris: Vec<String>,
    /// Whether the app has a server that can keep a secret. An app that runs
    /// in the browser or on the person's own device cannot.
    #[graphql(default)]
    pub confidential: bool,
}

#[derive(InputObject)]
pub struct UpdateOauthClientInput {
    pub name: Option<String>,
    pub redirect_uris: Option<Vec<String>>,
}

#[Object]
impl OauthQuery {
    /// The apps that are registered, or that somebody let in.
    async fn oauth_clients(
        &self,
        ctx: &Context<'_>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<GqlOauthClientList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let page = ListClients {
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let all = clients::list(state, &auth, page).await.map_err(gql_error)?;
        Ok(GqlOauthClientList {
            items: all.items.into_iter().map(Into::into).collect(),
            total: all.total,
        })
    }
}

#[Object]
impl OauthMutation {
    /// Register an app that may ask people for access.
    async fn create_oauth_client(
        &self,
        ctx: &Context<'_>,
        input: CreateOauthClientInput,
    ) -> Result<GqlRegisteredOauthClient> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let input = NewClient {
            name: input.name,
            redirect_uris: input.redirect_uris,
            confidential: input.confidential,
        };
        let made = clients::create(state, &auth, input)
            .await
            .map_err(gql_error)?;
        Ok(made.into())
    }

    async fn update_oauth_client(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateOauthClientInput,
    ) -> Result<GqlOauthClient> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let change = ClientChange {
            name: input.name,
            redirect_uris: input.redirect_uris,
        };
        let client = clients::update(state, &auth, id, change)
            .await
            .map_err(gql_error)?;
        Ok(client.into())
    }

    /// Give an app a new secret. The old one stops working at once.
    async fn rotate_oauth_client_secret(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> Result<GqlRegisteredOauthClient> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let client = clients::rotate_secret(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(client.into())
    }

    /// Remove an app, which disconnects everybody from it.
    async fn delete_oauth_client(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        clients::delete(state, &auth, id).await.map_err(gql_error)?;
        Ok(true)
    }
}

impl From<ClientSummary> for GqlOauthClient {
    fn from(client: ClientSummary) -> Self {
        Self {
            id: client.id.into(),
            client_id: client.client_id,
            name: client.name,
            redirect_uris: client.redirect_uris,
            confidential: client.confidential,
            from_document: client.from_document,
            people: client.people,
            created_at: client.created_at.to_rfc3339(),
        }
    }
}

impl From<RegisteredClient> for GqlRegisteredOauthClient {
    fn from(made: RegisteredClient) -> Self {
        Self {
            client: made.client.into(),
            client_secret: made.client_secret,
        }
    }
}
