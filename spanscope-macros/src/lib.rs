//! Attribute macro entry point for spanscope.
//!
//! Disabled expansion returns the input tokens without parsing the function or
//! its arguments. Enabled expansion instruments synchronous and async functions.
//! `#[memo]` follows the same rule with its own `memo` feature.

use proc_macro::TokenStream;

/// Profiles one function invocation when the runtime's `enabled` feature is set.
///
/// Supported syntax is `#[trace]`, `#[trace(root)]`,
/// `#[trace(name = "label", tags("one", "two"))]`, `#[trace(track(arg))]`, and
/// `#[trace(memo_probe)]`. `track` names reference arguments (or `self`) whose
/// field accesses and value changes are recorded when the `object-tracking`
/// feature is set. `memo_probe`, `memo_probe(result)`, or
/// `memo_probe(key = (a, b), result)` fingerprints arguments (and results) to
/// report memoization candidates.
///
/// `flow` declares which data the function reads and writes, recorded when the
/// `dataflow` feature is set. Alone, it follows the signature: every argument is
/// read, `&mut` arguments are also written, and the result is written.
/// `flow(in = (a, b), inout = (state), out = result)` replaces that with
/// explicit lists, where `result` is the return value; whatever the lists leave
/// out is treated as irrelevant.
///
/// A function that is not `async` but returns `impl Future`,
/// `Pin<Box<dyn Future>>`, or `BoxFuture` is measured like an `async fn`: the
/// span covers the returned future's polls, not the call that creates it. This
/// includes methods under `#[async_trait]`. A named future type is not
/// recognized, and such a call records only the creation of the future.
#[proc_macro_attribute]
pub fn trace(arguments: TokenStream, function: TokenStream) -> TokenStream {
    #[cfg(not(feature = "enabled"))]
    {
        let _ = arguments;
        function
    }

    #[cfg(feature = "enabled")]
    {
        enabled::expand(arguments, function)
    }
}

/// Memoizes a pure function when the runtime's `memo` feature is set.
///
/// Options: `key = (expr, ...)`, `max_entries = n` or `max_bytes = n`,
/// `on_full = skip | clear`, `toggle = "ENV"`, `verify = "ENV"`,
/// `verify_eq = path`, `value_size = path`, `name = "label"`,
/// `scope = global | field(self.cache)`, and `cache_none = bool`.
/// Without the feature the function is returned unchanged.
#[proc_macro_attribute]
pub fn memo(arguments: TokenStream, function: TokenStream) -> TokenStream {
    #[cfg(not(feature = "memo"))]
    {
        let _ = arguments;
        function
    }

    #[cfg(feature = "memo")]
    {
        memo::expand(arguments.into(), function.into()).into()
    }
}

#[cfg(feature = "memo")]
mod memo;

/// Makes a struct or enum trackable by `#[trace(track(...))]`.
///
/// Generates nothing unless the runtime's `object-tracking` feature is set.
#[proc_macro_derive(Tracked, attributes(tracked))]
pub fn tracked(input: TokenStream) -> TokenStream {
    #[cfg(not(feature = "object-tracking"))]
    {
        let _ = input;
        TokenStream::new()
    }

    #[cfg(feature = "object-tracking")]
    {
        tracking::derive(input)
    }
}

#[cfg(feature = "object-tracking")]
mod tracking;

#[cfg(feature = "enabled")]
mod flow;

#[cfg(feature = "enabled")]
mod enabled {
    use crate::flow::{Flow, Hooks};
    use proc_macro::TokenStream;
    use proc_macro2::TokenStream as TokenStream2;
    use quote::{quote, ToTokens};
    use syn::parse::Parser;
    use syn::punctuated::Punctuated;
    use syn::visit_mut::{self, VisitMut};
    use syn::{
        parse_quote, Error, Expr, ImplItemFn, ItemFn, Lit, LitStr, Meta, Token, TraitItemFn,
    };

    #[derive(Default)]
    struct Options {
        root: bool,
        name: Option<LitStr>,
        tags: Vec<LitStr>,
        has_tags: bool,
        track: Vec<syn::Ident>,
        has_track: bool,
        probe: Option<Probe>,
        flow: Option<Flow>,
        size: Option<Expr>,
    }

    #[derive(Default)]
    struct Probe {
        key: Option<Vec<Expr>>,
        result: bool,
        values: bool,
    }

    fn parse_probe(tokens: TokenStream2) -> Result<Probe, Error> {
        let mut probe = Probe::default();
        for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(tokens)? {
            match meta {
                Meta::Path(path) if path.is_ident("result") && !probe.result => probe.result = true,
                Meta::Path(path) if path.is_ident("values") && !probe.values => probe.values = true,
                Meta::NameValue(pair) if pair.path.is_ident("key") && probe.key.is_none() => {
                    probe.key = Some(match pair.value {
                        Expr::Tuple(tuple) => tuple.elems.into_iter().collect(),
                        Expr::Paren(paren) => vec![*paren.expr],
                        other => vec![other],
                    })
                }
                other => {
                    return Err(Error::new_spanned(
                        other,
                        "expected memo_probe(result, values) or memo_probe(key = (...), result, values)",
                    ))
                }
            }
        }
        Ok(probe)
    }

    fn parse_options(tokens: TokenStream2) -> Result<Options, Error> {
        let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
        let metas = parser.parse2(tokens)?;
        let mut options = Options::default();
        for meta in metas {
            match meta {
                Meta::Path(path) if path.is_ident("root") => {
                    if options.root {
                        return Err(Error::new_spanned(path, "duplicate root option"));
                    }
                    options.root = true;
                }
                Meta::NameValue(pair) if pair.path.is_ident("name") => {
                    if options.name.is_some() {
                        return Err(Error::new_spanned(pair, "duplicate name option"));
                    }
                    match pair.value {
                        Expr::Lit(expr) => match expr.lit {
                            Lit::Str(lit) => options.name = Some(lit),
                            lit => {
                                return Err(Error::new_spanned(
                                    lit,
                                    "name must be a string literal",
                                ))
                            }
                        },
                        other => {
                            return Err(Error::new_spanned(other, "name must be a string literal"))
                        }
                    }
                }
                Meta::NameValue(pair) if pair.path.is_ident("size") => {
                    if options.size.is_some() {
                        return Err(Error::new_spanned(pair, "duplicate size option"));
                    }
                    options.size = Some(pair.value);
                }
                Meta::List(list) if list.path.is_ident("tags") => {
                    if options.has_tags {
                        return Err(Error::new_spanned(list, "duplicate tags option"));
                    }
                    options.has_tags = true;
                    options.tags = Punctuated::<LitStr, Token![,]>::parse_terminated
                        .parse2(list.tokens)?
                        .into_iter()
                        .collect();
                }
                Meta::List(list) if list.path.is_ident("track") => {
                    if options.has_track {
                        return Err(Error::new_spanned(list, "duplicate track option"));
                    }
                    options.has_track = true;
                    let parser = |input: syn::parse::ParseStream<'_>| {
                        Punctuated::<syn::Ident, Token![,]>::parse_terminated_with(
                            input,
                            syn::ext::IdentExt::parse_any,
                        )
                    };
                    options.track = parser.parse2(list.tokens)?.into_iter().collect();
                }
                Meta::Path(path) if path.is_ident("memo_probe") => {
                    if options.probe.is_some() {
                        return Err(Error::new_spanned(path, "duplicate memo_probe option"));
                    }
                    options.probe = Some(Probe::default());
                }
                Meta::List(list) if list.path.is_ident("memo_probe") => {
                    if options.probe.is_some() {
                        return Err(Error::new_spanned(list, "duplicate memo_probe option"));
                    }
                    options.probe = Some(parse_probe(list.tokens)?);
                }
                Meta::Path(path) if path.is_ident("flow") => {
                    if options.flow.replace(Flow::from_signature()).is_some() {
                        return Err(Error::new_spanned(path, "duplicate flow option"));
                    }
                }
                Meta::List(list) if list.path.is_ident("flow") => {
                    let flow = Flow::parse(list.tokens.clone())?;
                    if options.flow.replace(flow).is_some() {
                        return Err(Error::new_spanned(list, "duplicate flow option"));
                    }
                }
                other => return Err(Error::new_spanned(
                    other,
                    "expected root, name = \"...\", tags(\"...\"), size = expression, track(...), memo_probe, or flow",
                )),
            }
        }
        Ok(options)
    }

    /// How a non-async signature hands its future to the caller.
    enum Returned {
        /// `impl Future`.
        Opaque,
        /// `Pin<Box<dyn Future>>`, or `futures`' `BoxFuture` / `LocalBoxFuture`.
        Boxed,
    }

    fn is_future(bound: &syn::TypeParamBound) -> bool {
        matches!(bound, syn::TypeParamBound::Trait(bound)
            if bound.path.segments.last().is_some_and(|last| last.ident == "Future"))
    }

    fn only_argument<'a>(path: &'a syn::TypePath, name: &str) -> Option<&'a syn::Type> {
        let last = path
            .path
            .segments
            .last()
            .filter(|last| last.ident == name)?;
        match &last.arguments {
            syn::PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
                Some(syn::GenericArgument::Type(ty)) => Some(ty),
                _ => None,
            },
            _ => None,
        }
    }

    /// Recognizes functions that return a future instead of being `async`,
    /// including what `#[async_trait]` leaves behind.
    fn returned_future(signature: &syn::Signature) -> Result<Option<Returned>, Error> {
        let syn::ReturnType::Type(_, ty) = &signature.output else {
            return Ok(None);
        };
        match &**ty {
            syn::Type::ImplTrait(opaque) if opaque.bounds.iter().any(is_future) => {
                // The wrapper implements `Future` and auto traits only.
                let unsupported = opaque.bounds.iter().find(|bound| {
                    let syn::TypeParamBound::Trait(item) = bound else {
                        return false;
                    };
                    let last = item.path.segments.last();
                    !is_future(bound)
                        && !last.is_some_and(|last| {
                            ["Send", "Sync", "Unpin"]
                                .iter()
                                .any(|name| last.ident == name)
                        })
                });
                match unsupported {
                    Some(bound) => Err(Error::new_spanned(
                        bound,
                        "trace supports returned futures bounded by Future, Send, Sync, Unpin, \
                         and lifetimes only",
                    )),
                    None => Ok(Some(Returned::Opaque)),
                }
            }
            syn::Type::Path(path) => {
                let boxed = only_argument(path, "Pin").and_then(|inner| match inner {
                    syn::Type::Path(inner) => only_argument(inner, "Box"),
                    _ => None,
                });
                let dynamic = matches!(boxed, Some(syn::Type::TraitObject(object))
                    if object.bounds.iter().any(is_future));
                let alias = path.path.segments.last().is_some_and(|last| {
                    last.ident == "BoxFuture" || last.ident == "LocalBoxFuture"
                });
                Ok((dynamic || alias).then_some(Returned::Boxed))
            }
            _ => Ok(None),
        }
    }

    /// Wraps every future the function returns, at its tail and at `return`.
    struct WrapReturned<'a> {
        kind: Returned,
        output: &'a syn::Type,
        runtime: &'a TokenStream2,
        root: bool,
    }

    impl WrapReturned<'_> {
        fn wrap(&self, value: &Expr) -> Expr {
            let (runtime, root, output) = (self.runtime, self.root, self.output);
            let traced = |future: TokenStream2| quote!(#runtime::__private::trace_future(#future, &DESCRIPTOR, #root));
            match self.kind {
                Returned::Opaque => {
                    let traced = traced(value.to_token_stream());
                    parse_quote!(#traced)
                }
                Returned::Boxed => {
                    // `Box::pin(async ..)` needs no second allocation.
                    if let Expr::Call(call) = value {
                        if let (Expr::Path(function), Some(Expr::Async(future)), 1) =
                            (&*call.func, call.args.first(), call.args.len())
                        {
                            let mut names = function.path.segments.iter().rev();
                            if names.next().is_some_and(|name| name.ident == "pin")
                                && names.next().is_some_and(|name| name.ident == "Box")
                            {
                                let traced = traced(future.to_token_stream());
                                return parse_quote!(#function(#traced));
                            }
                        }
                    }
                    let traced = traced(quote!(__spanscope_future));
                    parse_quote!({
                        let __spanscope_future: #output = #value;
                        ::std::boxed::Box::pin(#traced)
                    })
                }
            }
        }

        fn wrap_block(&mut self, block: &mut syn::Block) {
            self.visit_block_mut(block);
            let Some(last) = block.stmts.last_mut() else {
                return;
            };
            let tail = match &*last {
                syn::Stmt::Expr(Expr::Return(_), None) => return,
                syn::Stmt::Expr(tail, None) => tail.clone(),
                syn::Stmt::Macro(tail) if tail.semi_token.is_none() => {
                    Expr::Macro(syn::ExprMacro {
                        attrs: tail.attrs.clone(),
                        mac: tail.mac.clone(),
                    })
                }
                _ => return,
            };
            *last = syn::Stmt::Expr(self.wrap(&tail), None);
        }
    }

    impl VisitMut for WrapReturned<'_> {
        fn visit_expr_return_mut(&mut self, node: &mut syn::ExprReturn) {
            visit_mut::visit_expr_return_mut(self, node);
            if let Some(value) = node.expr.as_mut() {
                **value = self.wrap(value);
            }
        }
        // `return` inside these leaves something other than this function.
        fn visit_expr_async_mut(&mut self, _: &mut syn::ExprAsync) {}
        fn visit_expr_closure_mut(&mut self, _: &mut syn::ExprClosure) {}
        fn visit_item_mut(&mut self, _: &mut syn::Item) {}
    }

    pub(crate) fn runtime_path() -> Result<TokenStream2, Error> {
        match proc_macro_crate::crate_name("spanscope") {
            Ok(proc_macro_crate::FoundCrate::Itself) => Ok(quote!(::spanscope)),
            Ok(proc_macro_crate::FoundCrate::Name(name)) => {
                let ident = syn::Ident::new(&name, proc_macro2::Span::call_site());
                Ok(quote!(::#ident))
            }
            Err(error) => Err(Error::new(proc_macro2::Span::call_site(), error)),
        }
    }

    fn check_signature(signature: &syn::Signature) -> Result<(), Error> {
        if let Some(constness) = signature.constness.as_ref() {
            return Err(Error::new_spanned(
                constness,
                "const fn instrumentation requires runtime timing and is unsupported",
            ));
        }
        if let Some(unsafety) = signature.unsafety.as_ref() {
            return Err(Error::new_spanned(
                unsafety,
                "unsafe fn instrumentation is not supported; use a safe wrapper or manual span",
            ));
        }
        Ok(())
    }

    fn instrument_block(
        signature: &syn::Signature,
        block: &mut syn::Block,
        options: Options,
    ) -> Result<(), Error> {
        check_signature(signature)?;
        check_tracked(signature, &options.track)?;
        let runtime = runtime_path()?;
        let ident = &signature.ident;
        let name = options.name.map_or_else(
            || quote!(concat!(module_path!(), "::", stringify!(#ident))),
            |literal| quote!(#literal),
        );
        let root = options.root;
        let tags = options.tags;
        let descriptor: syn::Stmt = parse_quote! {
            static DESCRIPTOR: #runtime::__private::SpanDescriptor =
                #runtime::__private::SpanDescriptor::new(
                    #name, file!(), line!(), &[#(#tags),*]
                ).of_function(stringify!(#ident));
        };
        let returned = returned_future(signature)?;
        if returned.is_some()
            && (options.probe.is_some() || !options.track.is_empty() || options.flow.is_some())
        {
            return Err(Error::new_spanned(
                &signature.output,
                "track(...), memo_probe, and flow are unsupported on functions returning a future",
            ));
        }
        if let Some(size) = &options.size {
            if signature.asyncness.is_some() || returned.is_some() {
                return Err(Error::new_spanned(
                    size,
                    "size supports synchronous functions only",
                ));
            }
            // Runs right after the span opens, before the body can move arguments.
            block
                .stmts
                .insert(0, parse_quote!(#runtime::__private::size((#size) as u64);));
        }
        let flow = match options.flow {
            Some(flow) => flow.hooks(signature, &runtime)?,
            None => Hooks::default(),
        };
        if let Some(probe) = options.probe {
            if !options.track.is_empty() {
                return Err(Error::new_spanned(
                    &options.track[0],
                    "memo_probe cannot be combined with track(...)",
                ));
            }
            return probe_block(signature, block, probe, &flow, &runtime, &descriptor, root);
        }
        #[cfg(feature = "object-tracking")]
        if !options.track.is_empty() {
            *block = crate::tracking::instrument_tracked(
                signature,
                block,
                &options.track,
                &flow,
                &runtime,
                &descriptor,
                root,
            );
            return Ok(());
        }
        if !flow.is_empty() {
            *block = flow_block(signature, block, &flow, &runtime, &descriptor, root);
            return Ok(());
        }
        if signature.asyncness.is_some() {
            let original = block.clone();
            *block = parse_quote!({
                #descriptor
                #runtime::__private::trace_future(async move #original, &DESCRIPTOR, #root).await
            });
        } else if let (Some(kind), syn::ReturnType::Type(_, output)) = (returned, &signature.output)
        {
            WrapReturned {
                kind,
                output,
                runtime: &runtime,
                root,
            }
            .wrap_block(block);
            block.stmts.insert(0, descriptor);
        } else {
            block.stmts.insert(
                0,
                parse_quote! {
                    let _spanscope_guard = #runtime::__private::enter(&DESCRIPTOR, #root);
                },
            );
            block.stmts.insert(0, descriptor);
        }
        Ok(())
    }

    /// Records the declared accesses around the body.
    fn flow_block(
        signature: &syn::Signature,
        body: &syn::Block,
        flow: &Hooks,
        runtime: &TokenStream2,
        descriptor: &syn::Stmt,
        root: bool,
    ) -> syn::Block {
        let Hooks {
            enter,
            exit,
            reborrow,
        } = flow;
        // An opaque result type cannot be named in an annotation.
        let output = match &signature.output {
            syn::ReturnType::Default => Some(quote!(())),
            syn::ReturnType::Type(_, ty) if !contains_impl(ty.to_token_stream()) => {
                Some(ty.to_token_stream())
            }
            syn::ReturnType::Type(..) => None,
        };
        if signature.asyncness.is_some() {
            let annotation = output.map(|ty| quote!(: #ty));
            parse_quote!({
                #descriptor
                #runtime::__private::trace_future(async move {
                    #enter
                    #[allow(clippy::let_unit_value)]
                    let __spanscope_result #annotation = {
                        #reborrow
                        async #body.await
                    };
                    #exit
                    __spanscope_result
                }, &DESCRIPTOR, #root).await
            })
        } else {
            let annotation = output.map(|ty| quote!(-> #ty));
            parse_quote!({
                #descriptor
                let _spanscope_guard = #runtime::__private::enter(&DESCRIPTOR, #root);
                #enter
                #[allow(clippy::redundant_closure_call, clippy::let_unit_value)]
                let __spanscope_result = {
                    #reborrow
                    (|| #annotation #body)()
                };
                #exit
                __spanscope_result
            })
        }
    }

    /// Fingerprints the arguments on entry and the result on return.
    fn probe_block(
        signature: &syn::Signature,
        block: &mut syn::Block,
        probe: Probe,
        flow: &Hooks,
        runtime: &TokenStream2,
        descriptor: &syn::Stmt,
        root: bool,
    ) -> Result<(), Error> {
        if let Some(token) = &signature.asyncness {
            return Err(Error::new_spanned(
                token,
                "memo_probe supports synchronous functions only",
            ));
        }
        let output = match &signature.output {
            syn::ReturnType::Default => quote!(()),
            syn::ReturnType::Type(_, ty) => {
                if contains_impl(ty.to_token_stream()) {
                    return Err(Error::new_spanned(
                        ty,
                        "memo_probe needs a concrete return type, not `impl Trait`",
                    ));
                }
                ty.to_token_stream()
            }
        };
        let key = match probe.key {
            Some(key) => key,
            None => {
                let mut key = Vec::<Expr>::new();
                for input in &signature.inputs {
                    if let syn::FnArg::Typed(typed) = input {
                        let syn::Pat::Ident(pat) = &*typed.pat else {
                            return Err(Error::new_spanned(
                                &typed.pat,
                                "memo_probe needs named arguments; use memo_probe(key = (...))",
                            ));
                        };
                        let ident = &pat.ident;
                        key.push(parse_quote!(#ident));
                    }
                }
                key
            }
        };
        let arguments = match key.as_slice() {
            [single] => quote!(&(#single)),
            many => quote!(&(#(&(#many),)*)),
        };
        let result = if probe.result {
            quote!(::core::option::Option::Some(
                #runtime::__private::memo_fingerprint(&__spanscope_result)
            ))
        } else {
            quote!(::core::option::Option::None)
        };
        let results = probe.result;
        let values = probe.values.then(|| {
            quote!(#runtime::__private::probe_value(
                &__SPANSCOPE_PROBE, __spanscope_arguments, #arguments
            );)
        });
        let original = block.clone();
        let Hooks { enter, exit, .. } = flow;
        *block = parse_quote!({
            #descriptor
            let _spanscope_guard = #runtime::__private::enter(&DESCRIPTOR, #root);
            #enter
            static __SPANSCOPE_PROBE: #runtime::__private::MemoProbe =
                #runtime::__private::MemoProbe::new(&DESCRIPTOR, #results);
            let __spanscope_arguments = #runtime::__private::memo_fingerprint(#arguments);
            #values
            #[allow(clippy::redundant_closure_call)]
            let __spanscope_result: #output = (|| -> #output #original)();
            #runtime::__private::probe_record(
                &__SPANSCOPE_PROBE,
                &_spanscope_guard,
                __spanscope_arguments,
                #result,
            );
            #exit
            __spanscope_result
        });
        Ok(())
    }

    fn contains_impl(tokens: TokenStream2) -> bool {
        tokens.into_iter().any(|token| match token {
            proc_macro2::TokenTree::Ident(ident) => ident == "impl",
            proc_macro2::TokenTree::Group(group) => contains_impl(group.stream()),
            _ => false,
        })
    }

    /// Tracked arguments must be references that remain usable after the body.
    fn check_tracked(signature: &syn::Signature, tracked: &[syn::Ident]) -> Result<(), Error> {
        if tracked.is_empty() {
            return Ok(());
        }
        for (index, ident) in tracked.iter().enumerate() {
            if tracked[..index].contains(ident) {
                return Err(Error::new_spanned(ident, "duplicate tracked argument"));
            }
            let reference = signature.inputs.iter().find_map(|input| match input {
                syn::FnArg::Receiver(receiver) if ident == "self" => Some(
                    receiver.reference.is_some() || matches!(*receiver.ty, syn::Type::Reference(_)),
                ),
                syn::FnArg::Typed(typed) => match &*typed.pat {
                    syn::Pat::Ident(pat) if pat.ident == *ident => {
                        Some(matches!(*typed.ty, syn::Type::Reference(_)))
                    }
                    _ => None,
                },
                _ => None,
            });
            match reference {
                None => {
                    return Err(Error::new_spanned(
                        ident,
                        "track(...) must name an argument of this function",
                    ))
                }
                Some(false) => return Err(Error::new_spanned(
                    ident,
                    "tracked arguments must be references such as &T, &mut T, &self, or &mut self",
                )),
                Some(true) => {}
            }
        }
        if let syn::ReturnType::Type(_, ty) = &signature.output {
            if matches!(**ty, syn::Type::Never(_)) || borrows(ty.to_token_stream()) {
                return Err(Error::new_spanned(
                    ty,
                    "track(...) is unsupported on functions returning borrowed data or `!`",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn borrows(tokens: TokenStream2) -> bool {
        tokens.into_iter().any(|token| match token {
            proc_macro2::TokenTree::Punct(punct) => {
                punct.as_char() == '&' || punct.as_char() == '\''
            }
            proc_macro2::TokenTree::Group(group) => borrows(group.stream()),
            _ => false,
        })
    }

    fn instrument(mut function: ItemFn, options: Options) -> Result<TokenStream2, Error> {
        instrument_block(&function.sig, &mut function.block, options)?;
        Ok(function.into_token_stream())
    }

    fn instrument_method(
        mut function: ImplItemFn,
        options: Options,
    ) -> Result<TokenStream2, Error> {
        instrument_block(&function.sig, &mut function.block, options)?;
        Ok(function.into_token_stream())
    }

    fn instrument_trait_method(
        mut function: TraitItemFn,
        options: Options,
    ) -> Result<TokenStream2, Error> {
        let Some(block) = function.default.as_mut() else {
            return Err(Error::new_spanned(
                function.sig,
                "trace requires a function body",
            ));
        };
        instrument_block(&function.sig, block, options)?;
        Ok(function.into_token_stream())
    }

    pub(super) fn expand(arguments: TokenStream, function: TokenStream) -> TokenStream {
        let arguments: TokenStream2 = arguments.into();
        let function: TokenStream2 = function.into();
        let result = parse_options(arguments).and_then(|options| {
            // Free functions and methods share syntax for many signatures.
            if let Ok(item) = syn::parse2::<ItemFn>(function.clone()) {
                instrument(item, options)
            } else if let Ok(item) = syn::parse2::<ImplItemFn>(function.clone()) {
                instrument_method(item, options)
            } else if let Ok(item) = syn::parse2::<TraitItemFn>(function.clone()) {
                instrument_trait_method(item, options)
            } else {
                Err(Error::new_spanned(
                    function,
                    "trace supports functions and methods with bodies",
                ))
            }
        });
        result.unwrap_or_else(Error::into_compile_error).into()
    }
}
