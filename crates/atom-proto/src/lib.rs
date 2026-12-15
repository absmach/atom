//! Rust bindings for Atom's gRPC contracts, generated from `proto/` at the
//! repository root. They live in their own crate so the generated code is
//! compiled once, and again only when a contract changes.
//!
//! Tonic's service traits return `tonic::Status`, which is large on purpose;
//! the generated signatures cannot change it.

pub mod atom {
    #[allow(clippy::result_large_err)]
    pub mod v1 {
        tonic::include_proto!("atom.v1");
    }
}

pub mod broker {
    pub mod auth {
        #[allow(clippy::result_large_err)]
        pub mod v1 {
            tonic::include_proto!("broker.auth.v1");
        }
    }
}
