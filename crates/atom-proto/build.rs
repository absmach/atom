// Generates the client and server sides of every contract. Atom serves
// `atom.v1` and `broker.auth.v1` and is a client of the callout service; the
// tests also run a mock callout server, so both sides are kept.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    tonic_build::configure().compile_protos(
        &[
            "../../proto/atom/v1/atom.proto",
            "../../proto/broker/v1/auth.proto",
            "../../proto/atom/v1/callout.proto",
        ],
        &["../../proto"],
    )?;
    Ok(())
}
