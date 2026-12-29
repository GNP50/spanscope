//! How generated code refers to the runtime crate.

use proc_macro2::{Span, TokenStream};
use proc_macro_crate::{crate_name, Error, FoundCrate};
use quote::quote;

pub(crate) fn runtime_path() -> Result<TokenStream, syn::Error> {
    resolve(crate_name("spanscope"))
}

fn resolve(found: Result<FoundCrate, Error>) -> Result<TokenStream, syn::Error> {
    match found {
        Ok(FoundCrate::Name(name)) => {
            let ident = syn::Ident::new(&name, Span::call_site());
            Ok(quote!(::#ident))
        }
        // Build systems such as Bazel run the compiler without a Cargo manifest, or
        // with one that does not list the crate. There it goes by its own name.
        Ok(FoundCrate::Itself)
        | Err(Error::CargoManifestDirNotSet | Error::NotFound(_) | Error::CrateNotFound { .. }) => {
            Ok(quote!(::spanscope))
        }
        Err(error) => Err(syn::Error::new(Span::call_site(), error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_name_in_the_manifest() {
        let renamed = resolve(Ok(FoundCrate::Name("instrumentation".into()))).unwrap();
        assert_eq!(renamed.to_string(), quote!(::instrumentation).to_string());
    }

    #[test]
    fn works_without_a_manifest() {
        for error in [
            Error::CargoManifestDirNotSet,
            Error::NotFound("/sandbox".into()),
        ] {
            let path = resolve(Err(error)).unwrap();
            assert_eq!(path.to_string(), quote!(::spanscope).to_string());
        }
    }
}
