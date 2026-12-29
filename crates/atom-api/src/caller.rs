//! Tells a browser's page whose cookie its request came with, so that the page
//! can say whom it was opened for from then on, and is refused once the browser
//! is somebody else's ([`CALLER_HEADER`]).

use axum::{body::Body, http::Request, middleware::Next, response::Response};

use crate::auth::{Caller, CALLER_HEADER};

pub async fn middleware(mut req: Request<Body>, next: Next) -> Response {
    let caller = Caller::default();
    req.extensions_mut().insert(caller.clone());
    let mut response = next.run(req).await;
    if let Some(value) = caller.header() {
        response.headers_mut().insert(CALLER_HEADER, value);
    }
    response
}
