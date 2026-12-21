//! Atom's operations over REST. A handler reads the request and writes the
//! answer; what the operation does, and who may do it, is the service's, the
//! same as over GraphQL.

pub mod api_endpoints;
pub mod app;
pub mod certificates;
pub mod credentials;
pub mod database;
pub mod entities;
pub mod invitations;
pub mod members;
pub mod platform;
pub mod tenants;

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        FromRequest, FromRequestParts,
    },
    response::{IntoResponse, Response},
};

use crate::error::AppError;

/// A request's JSON body, path or query. One that cannot be read is an error
/// like any other: JSON, with a code.
#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(Unreadable))]
pub struct Json<T>(pub T);

#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(Unreadable))]
pub struct Path<T>(pub T);

#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(Unreadable))]
pub struct Query<T>(pub T);

pub struct Unreadable(AppError);

impl IntoResponse for Unreadable {
    fn into_response(self) -> Response {
        self.0.into_response()
    }
}

impl From<JsonRejection> for Unreadable {
    fn from(rejection: JsonRejection) -> Self {
        Self(match rejection.status() {
            axum::http::StatusCode::PAYLOAD_TOO_LARGE => {
                AppError::payload_too_large(rejection.body_text())
            }
            _ => AppError::bad_request(rejection.body_text()),
        })
    }
}

impl From<PathRejection> for Unreadable {
    fn from(rejection: PathRejection) -> Self {
        Self(AppError::bad_request(rejection.body_text()))
    }
}

impl From<QueryRejection> for Unreadable {
    fn from(rejection: QueryRejection) -> Self {
        Self(AppError::bad_request(rejection.body_text()))
    }
}
