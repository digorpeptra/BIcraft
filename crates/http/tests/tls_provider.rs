//! The build has one cryptography provider, aws-lc-rs: a test binary of its own, so nothing
//! installs a process default before it looks.

#[test]
#[expect(
    deprecated,
    reason = "only `ClientConfig::builder` chooses a provider from the build's features, which is under test"
)]
fn aws_lc_rs_is_the_only_provider() {
    // with no default installed, rustls takes the provider of the build's features, and panics
    // when two are compiled in (ring's beside aws-lc-rs's) or none; in a workspace run the
    // features are those of every crate together
    let _ = rustls::ClientConfig::builder();
    bicraft_http::install_crypto_provider();
    let installed = rustls::crypto::CryptoProvider::get_default().expect("a default provider");
    assert_eq!(format!("{:?}", installed.key_provider), "AwsLcRs");
}
