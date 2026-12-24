//! Subject-driven certificate enrollment (PR-014).
//!
//! [`service`] owns every enrollment decision. [`http`] is the native protocol
//! adapter, [`est`] is the RFC 7030 adapter, and [`tls`] supplies the only
//! trusted peer-certificate assertion.

pub mod est;
pub mod http;
pub mod repo;
pub mod service;
pub mod tls;

/// The verified client certificate of a re-enrollment, or a refusal that is
/// observed here: a handler never runs for an extractor that fails.
fn reenrollment_peer(
    parts: &axum::http::request::Parts,
    transport: &'static str,
) -> Result<tls::VerifiedPeerCertificate, crate::error::AppError> {
    let peer = parts.extensions.get::<tls::VerifiedPeerCertificate>();
    peer.cloned().ok_or_else(|| {
        let error =
            crate::error::AppError::unauthorized("a verified client certificate is required");
        observe_missing_peer(transport, &error);
        error
    })
}

fn observe_missing_peer(transport: &'static str, error: &crate::error::AppError) {
    crate::metrics::record_pki_enrollment_peer_rejection(transport);
    tracing::debug!(
        audit.event = "certificate.reenroll",
        audit.outcome = "deny",
        audit.target_kind = "credential",
        enrollment.mode = "reenroll",
        enrollment.transport = transport,
        error = %error,
        "anonymous certificate re-enrollment rejected"
    );
}
