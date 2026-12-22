//! Links libcloudproviders, found through pkg-config.

fn main() {
    if let Err(err) = pkg_config::Config::new()
        .atleast_version("0.3")
        .probe("cloudproviders")
    {
        panic!("{err}");
    }
}
