//! `#[trace(flow(...))]`: which values a function reads and writes.

use proc_macro2::TokenStream as TokenStream2;
use quote::{quote, ToTokens};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::{parse_quote, Error, Expr, Ident, Token};

/// Statements around a function body. Empty without a flow declaration or
/// without the `dataflow` feature.
#[derive(Default)]
pub(crate) struct Hooks {
    /// Runs after the span was entered.
    pub(crate) enter: TokenStream2,
    /// Runs while `__spanscope_result` holds the result.
    pub(crate) exit: TokenStream2,
    /// Lets the body consume an `&mut` argument that `exit` still reads.
    pub(crate) reborrow: TokenStream2,
}

impl Hooks {
    pub(crate) fn is_empty(&self) -> bool {
        self.enter.is_empty()
    }
}

/// Explicit lists of `flow(in = (..), inout = (..), out = ..)`.
#[derive(Default)]
struct Lists {
    input: Option<Vec<Expr>>,
    inout: Option<Vec<Expr>>,
    output: Option<Vec<Expr>>,
}

/// A parsed `flow` option.
pub(crate) struct Flow(Option<Lists>);

/// Resolved accesses of one function.
struct Accesses {
    reads: Vec<Expr>,
    /// Places written before the function returns.
    writes: Vec<Expr>,
    result: bool,
}

impl Flow {
    /// Reads and writes follow from the signature.
    pub(crate) fn from_signature() -> Self {
        Self(None)
    }

    pub(crate) fn parse(tokens: TokenStream2) -> Result<Self, Error> {
        let mut lists = Lists::default();
        let parser = |input: ParseStream<'_>| {
            while !input.is_empty() {
                // `in` is a keyword, so this is not an ordinary meta item.
                let key = Ident::parse_any(input)?;
                input.parse::<Token![=]>()?;
                let value = match input.parse::<Expr>()? {
                    Expr::Tuple(tuple) => tuple.elems.into_iter().collect(),
                    Expr::Paren(paren) => vec![*paren.expr],
                    other => vec![other],
                };
                let list = match key.to_string().as_str() {
                    "in" => &mut lists.input,
                    "inout" => &mut lists.inout,
                    "out" => &mut lists.output,
                    _ => {
                        return Err(Error::new(
                            key.span(),
                            "expected flow(in = (...), inout = (...), out = result)",
                        ))
                    }
                };
                if list.replace(value).is_some() {
                    return Err(Error::new(key.span(), "duplicate flow list"));
                }
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
            }
            Ok(())
        };
        parser.parse2(tokens)?;
        Ok(Self(Some(lists)))
    }

    fn accesses(self, signature: &syn::Signature) -> Result<Accesses, Error> {
        let returns = match &signature.output {
            syn::ReturnType::Default => false,
            syn::ReturnType::Type(_, ty) => {
                !matches!(&**ty, syn::Type::Tuple(tuple) if tuple.elems.is_empty())
            }
        };
        let Some(lists) = self.0 else {
            let (reads, writes) = arguments(signature)?;
            return Ok(Accesses {
                reads,
                writes,
                result: returns,
            });
        };
        let mut writes = lists.inout.unwrap_or_default();
        let mut reads = lists.input.unwrap_or_default();
        reads.extend(writes.iter().cloned());
        let mut result = false;
        for output in lists.output.unwrap_or_default() {
            let named = matches!(&output, Expr::Path(path) if path.path.is_ident("result"));
            if named && returns {
                result = true;
            } else if named {
                return Err(Error::new_spanned(
                    output,
                    "out = result needs a function that returns a value",
                ));
            } else {
                writes.push(output);
            }
        }
        for place in &writes {
            if !matches!(
                place,
                Expr::Path(_) | Expr::Field(_) | Expr::Index(_) | Expr::Unary(_)
            ) {
                return Err(Error::new_spanned(
                    place,
                    "inout and out name an argument or one of its fields, or result",
                ));
            }
        }
        Ok(Accesses {
            reads,
            writes,
            result,
        })
    }

    /// Checks the declaration and generates its hooks.
    pub(crate) fn hooks(
        self,
        signature: &syn::Signature,
        runtime: &TokenStream2,
    ) -> Result<Hooks, Error> {
        let accesses = self.accesses(signature)?;
        if let syn::ReturnType::Type(_, ty) = &signature.output {
            if matches!(**ty, syn::Type::Never(_)) {
                return Err(Error::new_spanned(
                    ty,
                    "flow is unsupported on functions returning `!`",
                ));
            }
            if !accesses.writes.is_empty() && crate::enabled::borrows(ty.to_token_stream()) {
                return Err(Error::new_spanned(
                    ty,
                    "flow with written arguments is unsupported on functions returning borrowed data",
                ));
            }
        }
        let mut hooks = generate(&accesses, runtime);
        if !hooks.is_empty() {
            hooks.reborrow = reborrow(signature, &accesses.writes);
        }
        Ok(hooks)
    }
}

fn reborrow(signature: &syn::Signature, writes: &[Expr]) -> TokenStream2 {
    let bindings = signature.inputs.iter().filter_map(|input| {
        let syn::FnArg::Typed(typed) = input else {
            return None;
        };
        let syn::Pat::Ident(pat) = &*typed.pat else {
            return None;
        };
        let (mutability, ident) = (&pat.mutability, &pat.ident);
        let written = writes
            .iter()
            .any(|place| matches!(place, Expr::Path(path) if path.path.is_ident(ident)));
        let mutable =
            matches!(&*typed.ty, syn::Type::Reference(reference) if reference.mutability.is_some());
        (written && mutable).then(|| {
            quote! {
                #[allow(unused_variables)]
                let #mutability #ident = &mut *#ident;
            }
        })
    });
    quote!(#(#bindings)*)
}

/// Arguments read and written according to their types.
fn arguments(signature: &syn::Signature) -> Result<(Vec<Expr>, Vec<Expr>), Error> {
    let mut reads = Vec::new();
    let mut writes = Vec::new();
    for input in &signature.inputs {
        let (expr, ty): (Expr, &syn::Type) = match input {
            syn::FnArg::Receiver(receiver) => (parse_quote!(self), &receiver.ty),
            syn::FnArg::Typed(typed) => match &*typed.pat {
                syn::Pat::Ident(pat) => {
                    let ident = &pat.ident;
                    (parse_quote!(#ident), &typed.ty)
                }
                // An ignored argument is not an input.
                syn::Pat::Wild(_) => continue,
                other => {
                    return Err(Error::new_spanned(
                        other,
                        "flow needs named arguments; use flow(in = (...), out = result)",
                    ))
                }
            },
        };
        if matches!(ty, syn::Type::Reference(reference) if reference.mutability.is_some()) {
            writes.push(expr.clone());
        }
        reads.push(expr);
    }
    Ok((reads, writes))
}

#[cfg(not(feature = "dataflow"))]
fn generate(accesses: &Accesses, _: &TokenStream2) -> Hooks {
    // Declarations are checked in every build, so that enabling the feature
    // later cannot reveal a mistake.
    let _ = (&accesses.reads, accesses.result);
    Hooks::default()
}

#[cfg(feature = "dataflow")]
fn generate(accesses: &Accesses, runtime: &TokenStream2) -> Hooks {
    let label = |expr: &Expr| {
        let text = expr.to_token_stream().to_string();
        match expr {
            Expr::Path(_) | Expr::Field(_) | Expr::Index(_) | Expr::Unary(_) => {
                text.replace(' ', "")
            }
            _ => text,
        }
    };
    // Method resolution picks the best identity the type supports.
    let identify = |expr: &TokenStream2| quote!((&&&&#runtime::__private::Identify(&(#expr))).__spanscope_identify());
    let reads = accesses.reads.iter().map(|expr| {
        // The address of an argument passed by value means nothing.
        let place = if matches!(expr, Expr::Field(_) | Expr::Index(_)) {
            quote!(__spanscope_place)
        } else {
            quote!(__spanscope_reference)
        };
        let (label, expr) = (label(expr), expr.to_token_stream());
        let identity = identify(&expr);
        quote! {
            __spanscope_phase.read(
                #label,
                #identity,
                (&&&#runtime::__private::Place(&(#expr))).#place(),
            );
        }
    });
    let writes = accesses.writes.iter().map(|expr| {
        let (label, expr) = (label(expr), expr.to_token_stream());
        let identity = identify(&expr);
        quote! {
            __spanscope_phase.write(
                #label,
                #identity,
                (&&&#runtime::__private::Place(&(#expr))).__spanscope_place(),
            );
        }
    });
    let result = accesses.result.then(|| {
        let identity = identify(&quote!(__spanscope_result));
        quote! {
            __spanscope_phase.write("result", #identity, #runtime::__private::NOWHERE);
        }
    });
    let phase = |exit: bool, statements: TokenStream2| {
        quote! {
            #[allow(clippy::all, clippy::pedantic, unused_imports, unused_mut, unused_variables)]
            {
                if let ::core::option::Option::Some(mut __spanscope_phase) =
                    __spanscope_flow.phase(#exit)
                {
                    use #runtime::__private::flow_identity::*;
                    #statements
                }
            }
        }
    };
    let enter = phase(false, quote!(#(#reads)*));
    let exit = phase(true, quote!(#(#writes)* #result));
    Hooks {
        enter: quote! {
            let __spanscope_flow = #runtime::__private::FlowCall::enter();
            #enter
        },
        exit,
        reborrow: TokenStream2::new(),
    }
}
