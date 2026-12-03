//! A value the host knows where to get but could not read fails closed.

use haest_core::{KeySource, ModelError};

use super::{BUILTIN, CustomProviders, tests::registry};

/// Every key is there; every base URL's source is set and failed.
struct UrlFailed;

impl KeySource for UrlFailed {
    fn key(&self, name: &str) -> Option<String> {
        name.ends_with("_API_KEY").then(|| "k".to_string())
    }

    fn why_none(&self, name: &str) -> Option<String> {
        name.ends_with("_BASE_URL")
            .then(|| format!("{name}_COMMAND: exit 3"))
    }
}

/// A base URL the host could not read fails its provider with the host's
/// reason: the vendor's own URL never stands in for it, so a key meant for
/// a gateway never goes to the vendor.
#[test]
fn a_base_url_the_host_could_not_read_makes_its_provider_unavailable() {
    let reg = registry(UrlFailed, CustomProviders::new());
    for name in BUILTIN {
        match reg.resolve(&format!("{name}:m")) {
            Err(ModelError::Unavailable { provider, source }) => {
                assert_eq!(provider, name);
                assert!(source.to_string().contains("_BASE_URL_COMMAND"), "{source}");
            }
            other => panic!("{name}: {:?}", other.map(|r| r.model().to_string())),
        }
    }
}
