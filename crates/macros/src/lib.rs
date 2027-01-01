use proc_macro::TokenStream;
use proc_macro2::{Group, Span, TokenStream as Tokens, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Expr, ExprLit, FnArg, Ident, ImplItem, ItemImpl, Lit, LitStr, Meta, Path, Token,
    Type, parse_macro_input,
};

struct Args {
    class: LitStr,
    family: LitStr,
    read: Path,
}

impl Parse for Args {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let metas = Punctuated::<Meta, Token![,]>::parse_terminated(input)?;
        let (mut class, mut family, mut read) = (None, None, None);
        for meta in metas {
            let Meta::NameValue(pair) = meta else {
                return Err(syn::Error::new_spanned(meta, "expected `name = value`"));
            };
            let key = pair
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            match key.as_str() {
                "class" => class = Some(string(&pair.value)?),
                "family" => family = Some(string(&pair.value)?),
                "read" => match &pair.value {
                    Expr::Path(path) => read = Some(path.path.clone()),
                    other => {
                        return Err(syn::Error::new_spanned(
                            other,
                            "`read` names the type getters are on",
                        ));
                    }
                },
                _ => {
                    return Err(syn::Error::new_spanned(
                        pair.path,
                        "expected class, family or read",
                    ));
                }
            }
        }
        let missing =
            |what: &str| syn::Error::new(Span::call_site(), format!("#[api] needs `{what} = ...`"));
        Ok(Args {
            class: class.ok_or_else(|| missing("class"))?,
            family: family.ok_or_else(|| missing("family"))?,
            read: read.ok_or_else(|| missing("read"))?,
        })
    }
}

fn string(expr: &Expr) -> syn::Result<LitStr> {
    match expr {
        Expr::Group(group) => string(&group.expr),
        Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) => Ok(text.clone()),
        other => Err(syn::Error::new_spanned(other, "expected a string")),
    }
}

struct MemberArgs {
    property: Option<LitStr>,
    get: Option<Ident>,
    method: Option<LitStr>,
    args: Option<LitStr>,
    arg_types: Option<LitStr>,
    returns: Option<LitStr>,
    parallel: Option<LitStr>,
    event: Option<LitStr>,
    yields: bool,
    value_type: Option<LitStr>,
    reflect: Option<Expr>,
    replicate: bool,
    changed: bool,
    read_only: bool,
}

fn member_args(attribute: &Attribute) -> syn::Result<MemberArgs> {
    let metas = attribute.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
    let (mut property, mut get, mut value_type) = (None, None, None);
    let (mut method, mut args, mut arg_types, mut returns, mut parallel) =
        (None, None, None, None, None);
    let mut event = None;
    let mut reflect = None;
    let (mut replicate, mut changed, mut read_only) = (false, false, false);
    let mut yields = false;
    for meta in metas {
        match meta {
            Meta::Path(path) => match path.get_ident().map(ToString::to_string).as_deref() {
                Some("replicate") => replicate = true,
                Some("changed") => changed = true,
                Some("read_only") => read_only = true,
                Some("yields") => yields = true,
                _ => {
                    return Err(syn::Error::new_spanned(
                        path,
                        "expected replicate, changed, read_only or yields",
                    ));
                }
            },
            Meta::NameValue(pair) => {
                match pair.path.get_ident().map(ToString::to_string).as_deref() {
                    Some("property") => property = Some(string(&pair.value)?),
                    Some("method") => method = Some(string(&pair.value)?),
                    Some("event") => event = Some(string(&pair.value)?),
                    Some("args") => args = Some(string(&pair.value)?),
                    Some("arg_types") => arg_types = Some(string(&pair.value)?),
                    Some("returns") => returns = Some(string(&pair.value)?),
                    Some("parallel") => parallel = Some(string(&pair.value)?),
                    Some("ty") => value_type = Some(string(&pair.value)?),
                    Some("reflect") => reflect = Some(pair.value.clone()),
                    Some("get") => match &pair.value {
                        Expr::Path(path) if path.path.get_ident().is_some() => {
                            get = path.path.get_ident().cloned();
                        }
                        other => {
                            return Err(syn::Error::new_spanned(
                                other,
                                "`get` names a method of the read type",
                            ));
                        }
                    },
                    _ => {
                        return Err(syn::Error::new_spanned(
                            pair.path,
                            "expected property, get, ty, method, event, args, arg_types, returns, parallel or reflect",
                        ));
                    }
                }
            }
            other => return Err(syn::Error::new_spanned(other, "unexpected")),
        }
    }
    match (&property, &method, &event) {
        (None, None, Some(_)) => {}
        (Some(_), None, None) if get.is_none() && !read_only => {
            return Err(syn::Error::new_spanned(
                attribute,
                "#[api(property = ...)] needs `get = getter` (or `read_only` on the getter itself)",
            ));
        }
        (Some(_), None, None) | (None, Some(_), None) => {}
        _ => {
            return Err(syn::Error::new_spanned(
                attribute,
                "#[api] needs one of `property = \"Name\"`, `method = \"Name\"`, `event = \"Name\"`",
            ));
        }
    }
    Ok(MemberArgs {
        property,
        get,
        method,
        args,
        arg_types,
        returns,
        parallel,
        event,
        yields,
        value_type,
        reflect,
        replicate,
        changed,
        read_only,
    })
}

fn astra_type(ty: &Type) -> Option<String> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let inner = || match &segment.arguments {
        syn::PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
            Some(syn::GenericArgument::Type(inner)) => Some(inner.clone()),
            _ => None,
        },
        _ => None,
    };
    if segment.ident == "Option" {
        return astra_type(&inner()?).map(|inner| format!("{inner}?"));
    }
    if segment.ident == "Handle" {
        let Type::Path(class) = inner()? else {
            return None;
        };
        return Some(class.path.segments.last()?.ident.to_string());
    }
    named_astra_type(&segment.ident.to_string()).map(str::to_owned)
}

fn named_astra_type(last: &str) -> Option<&'static str> {
    Some(match last {
        "Vec3" => "Vector3",
        "Vec2" => "Vector2",
        "Transform" => "Transform",
        "Color" => "Color",
        "UDim2" => "UDim2",
        "Region3" => "Region3",
        "Ray" => "Ray",
        "NumberRange" => "NumberRange",
        "NumberSequence" => "NumberSequence",
        "ColorSequence" => "ColorSequence",
        "f32" | "f64" | "i32" | "u32" | "i64" => "number",
        "bool" => "boolean",
        "String" => "string",
        _ => return None,
    })
}

fn docs(attributes: &[Attribute]) -> String {
    attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("doc"))
        .filter_map(|attribute| match &attribute.meta {
            Meta::NameValue(pair) => string(&pair.value)
                .ok()
                .map(|text| text.value().trim().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_types(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut previous = ' ';
    for character in text.chars() {
        let arrow = character == '>' && previous == '-';
        previous = character;
        match character {
            _ if arrow => current.push(character),
            '(' | '{' | '[' | '<' => {
                depth += 1;
                current.push(character);
            }
            ')' | '}' | ']' | '>' => {
                depth -= 1;
                current.push(character);
            }
            ',' if depth == 0 => parts.push(std::mem::take(&mut current).trim().to_owned()),
            _ => current.push(character),
        }
    }
    parts.push(current.trim().to_owned());
    parts
}

fn lower_camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for character in name.trim_start_matches('_').chars() {
        if character == '_' {
            upper = true;
        } else if upper {
            out.extend(character.to_uppercase());
            upper = false;
        } else {
            out.push(character);
        }
    }
    out
}

fn returned(output: &syn::ReturnType) -> syn::Result<Type> {
    let syn::ReturnType::Type(_, ty) = output else {
        return Err(syn::Error::new_spanned(
            output,
            "an API method returns `Result<T, WorldError>`",
        ));
    };
    if let Type::Path(path) = &**ty
        && let Some(last) = path.path.segments.last()
        && last.ident == "Result"
        && let syn::PathArguments::AngleBracketed(arguments) = &last.arguments
        && let Some(syn::GenericArgument::Type(ok)) = arguments.args.first()
    {
        return Ok(ok.clone());
    }
    Err(syn::Error::new_spanned(
        ty,
        "an API method returns `Result<T, WorldError>`",
    ))
}

fn waited(ty: &Type) -> syn::Result<Type> {
    if let Type::Path(path) = ty
        && let Some(last) = path.path.segments.last()
        && last.ident == "Waits"
        && let syn::PathArguments::AngleBracketed(arguments) = &last.arguments
        && let Some(syn::GenericArgument::Type(inner)) = arguments.args.first()
    {
        return Ok(inner.clone());
    }
    Err(syn::Error::new_spanned(
        ty,
        "a yielding API method returns `Result<Waits<T>, WorldError>`",
    ))
}

fn is_unit(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(tuple) if tuple.elems.is_empty())
}

fn expand_method(
    class: &str,
    view: &Ident,
    method: &syn::ImplItemFn,
    name: &LitStr,
    member: &MemberArgs,
) -> syn::Result<(Tokens, Tokens)> {
    let astra = name.value();
    let function = &method.sig.ident;
    let reads = match method.sig.inputs.first() {
        Some(FnArg::Receiver(receiver)) => !receiver_mutable(receiver),
        _ => {
            return Err(syn::Error::new_spanned(
                &method.sig,
                "an API method is called on its view: it takes `&self` or `&mut self`",
            ));
        }
    };
    let parallel_read = member
        .parallel
        .as_ref()
        .is_some_and(|safety| safety.value() == "ReadParallel");
    if reads && parallel_read && view.to_string().ends_with("Mut") {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "a `ReadParallel` query is declared on the read view (`impl …Ref`), whose adapter \
             takes the World shared; on a `…Mut` view it would borrow the World mutably",
        ));
    }
    let mut rust_names = Vec::new();
    let mut types = Vec::new();
    for input in method.sig.inputs.iter().skip(1) {
        let FnArg::Typed(typed) = input else { continue };
        let syn::Pat::Ident(pattern) = &*typed.pat else {
            return Err(syn::Error::new_spanned(
                &typed.pat,
                "an API method's parameters are plain names",
            ));
        };
        rust_names.push(pattern.ident.clone());
        types.push((*typed.ty).clone());
    }
    let astra_names: Vec<String> = match &member.args {
        Some(names) => names
            .value()
            .split(',')
            .map(|name| name.trim().to_owned())
            .collect(),
        None => rust_names
            .iter()
            .map(|name| lower_camel(&name.to_string()))
            .collect(),
    };
    if astra_names.len() < types.len() {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "`args` names each parameter once",
        ));
    }
    let given: Option<Vec<String>> = member
        .arg_types
        .as_ref()
        .map(|types| split_types(&types.value()));
    let mut astra_types = Vec::new();
    for index in types.len()..astra_names.len() {
        if given.as_ref().and_then(|given| given.get(index)).is_none() {
            return Err(syn::Error::new_spanned(
                &method.sig,
                "a parameter only Astra takes is typed in `arg_types`",
            ));
        }
    }
    for index in 0..astra_names.len() {
        let named = given.as_ref().and_then(|given| given.get(index).cloned());
        let astra_ty = match (named, types.get(index)) {
            (Some(named), _) => named,
            (None, None) => unreachable!("checked above"),
            (None, Some(ty)) => astra_type(ty)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        ty,
                        "the Astra type of this parameter is not known: add `arg_types = \"...\"`",
                    )
                })?
                .to_owned(),
        };
        astra_types.push(astra_ty);
    }
    let mut output = returned(&method.sig.output)?;
    if member.yields {
        output = waited(&output)?;
    }
    let returns = match &member.returns {
        Some(returns) if returns.value().is_empty() => quote! { ::std::option::Option::None },
        Some(returns) => quote! { ::std::option::Option::Some(#returns) },
        None if is_unit(&output) || member.yields => quote! { ::std::option::Option::None },
        None => {
            let ty = astra_type(&output).ok_or_else(|| {
                syn::Error::new_spanned(
                    &output,
                    "the Astra type of what this returns is not known: add `returns = \"...\"`",
                )
            })?;
            quote! { ::std::option::Option::Some(#ty) }
        }
    };
    let parallel = match &member.parallel {
        Some(safety) => quote! { ::std::option::Option::Some(#safety) },
        None => quote! { ::std::option::Option::None },
    };
    let id = format!("{class}.{astra}");
    let doc = docs(&method.attrs);
    let rust = format!("{view}::{function}");
    let params = astra_names.iter().zip(&astra_types).map(|(name, ty)| {
        quote! { ::asterune_api_meta::Param { name: #name, ty: #ty } }
    });
    let yields = member.yields;
    let descriptor = quote! {
        ::asterune_api_meta::Member {
            id: #id,
            astra: #astra,
            kind: ::asterune_api_meta::Kind::Method {
                params: &[#(#params),*],
                returns: #returns,
                parallel: #parallel,
                reads: #reads,
                yields: #yields,
            },
            docs: #doc,
            rust: #rust,
        }
    };
    let receiver = if reads {
        quote! { &*view }
    } else {
        quote! { view }
    };
    let arm = if member.yields {
        format_ident!("method_yields")
    } else if reads {
        format_ident!("method_read")
    } else {
        format_ident!("method")
    };
    let step = quote! {
        $each!(
            $($context)*;
            #arm #astra,
            |view, (#(#rust_names,)*): (#(#types,)*)| #view::#function(#receiver, #(#rust_names),*),
            (#(#types,)*),
            #output
        );
    };
    Ok((descriptor, step))
}

fn expand_read_only(
    class: &str,
    view: &Ident,
    method: &syn::ImplItemFn,
    member: &MemberArgs,
) -> syn::Result<(Tokens, Tokens)> {
    let astra = member.property.as_ref().expect("a property").value();
    let getter = &method.sig.ident;
    let takes_self = matches!(
        method.sig.inputs.first(),
        Some(FnArg::Receiver(receiver))
            if !receiver_mutable(receiver)
                && matches!(receiver.kind, syn::ReceiverKind::Reference(..))
    );
    if !takes_self || method.sig.inputs.len() != 1 {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "a read-only property's getter takes `&self` and nothing else",
        ));
    }
    let syn::ReturnType::Type(_, value) = &method.sig.output else {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "a read-only property's getter returns its value",
        ));
    };
    let value_type = match &member.value_type {
        Some(name) => name.value(),
        None => astra_type(value)
            .ok_or_else(|| {
                syn::Error::new_spanned(
                    value,
                    "the Astra type of this value is not known: add `ty = \"...\"`",
                )
            })?
            .to_owned(),
    };
    let id = format!("{class}.{astra}");
    let doc = docs(&method.attrs);
    let rust = format!("{view}::{getter}");
    let (replicated, changed) = (member.replicate, member.changed);
    let descriptor = quote! {
        ::asterune_api_meta::Member {
            id: #id,
            astra: #astra,
            kind: ::asterune_api_meta::Kind::Property {
                value_type: #value_type,
                writable: false,
                replicated: #replicated,
                changed: #changed,
            },
            docs: #doc,
            rust: #rust,
        }
    };
    let step = quote! {
        $each!($($context)*; property_read #astra, #view::#getter);
    };
    Ok((descriptor, step))
}

fn optional(output: &syn::ReturnType) -> syn::Result<Type> {
    if let syn::ReturnType::Type(_, ty) = output
        && let Type::Path(path) = &**ty
        && let Some(last) = path.path.segments.last()
        && last.ident == "Option"
        && let syn::PathArguments::AngleBracketed(arguments) = &last.arguments
        && let Some(syn::GenericArgument::Type(inner)) = arguments.args.first()
    {
        return Ok(inner.clone());
    }
    Err(syn::Error::new_spanned(
        output,
        "an API event's decoder returns `Option<(args,)>`: its arguments, when the event is this signal",
    ))
}

fn expand_event(
    class: &str,
    view: &Ident,
    method: &syn::ImplItemFn,
    name: &LitStr,
    member: &MemberArgs,
) -> syn::Result<(Tokens, Tokens)> {
    let astra = name.value();
    let function = &method.sig.ident;
    let mut inputs = method.sig.inputs.iter();
    let event_type = match (inputs.next(), inputs.next()) {
        (Some(FnArg::Typed(typed)), None) => match &*typed.ty {
            Type::Reference(reference) => (*reference.elem).clone(),
            other => {
                return Err(syn::Error::new_spanned(
                    other,
                    "an API event's decoder takes the recorded event by reference",
                ));
            }
        },
        _ => {
            return Err(syn::Error::new_spanned(
                &method.sig,
                "an API event's decoder is `fn(&Event) -> Option<(args,)>`, with no receiver",
            ));
        }
    };
    let decoded = optional(&method.sig.output)?;
    let types: Vec<Type> = match &decoded {
        Type::Tuple(tuple) => tuple.elems.iter().cloned().collect(),
        other => {
            return Err(syn::Error::new_spanned(
                other,
                "an API event's arguments are a tuple: `Option<(f32,)>`, `Option<()>`",
            ));
        }
    };
    let names: Vec<String> = match &member.args {
        Some(names) if !names.value().trim().is_empty() => names
            .value()
            .split(',')
            .map(|name| name.trim().to_owned())
            .collect(),
        _ => Vec::new(),
    };
    if names.len() != types.len() {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "`args` names each of the event's arguments once",
        ));
    }
    let given: Option<Vec<String>> = member
        .arg_types
        .as_ref()
        .map(|types| split_types(&types.value()));
    let mut params = Vec::new();
    for (index, (name, ty)) in names.iter().zip(&types).enumerate() {
        let astra_ty = match given.as_ref().and_then(|given| given.get(index).cloned()) {
            Some(named) => named,
            None => astra_type(ty)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        ty,
                        "the Astra type of this argument is not known: add `arg_types = \"...\"`",
                    )
                })?
                .to_owned(),
        };
        params.push(quote! { ::asterune_api_meta::Param { name: #name, ty: #astra_ty } });
    }
    let id = format!("{class}.{astra}");
    let doc = docs(&method.attrs);
    let rust = format!("{view}::{function}");
    let descriptor = quote! {
        ::asterune_api_meta::Member {
            id: #id,
            astra: #astra,
            kind: ::asterune_api_meta::Kind::Event { params: &[#(#params),*] },
            docs: #doc,
            rust: #rust,
        }
    };
    let step = quote! {
        $each!(
            $($context)*;
            event #astra,
            #view::#function,
            #event_type,
            (#(#types,)*)
        );
    };
    Ok((descriptor, step))
}

#[proc_macro_attribute]
pub fn state(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "#[asterune::state] takes no arguments",
        )
        .to_compile_error()
        .into();
    }
    let item = parse_macro_input!(item as syn::Item);
    match &item {
        syn::Item::Struct(_) | syn::Item::Enum(_) => quote::quote! {
            #[derive(::asterune::serde::Serialize, ::asterune::serde::Deserialize)]
            #[serde(crate = "::asterune::serde")]
            #item
        }
        .into(),
        other => syn::Error::new_spanned(other, "#[asterune::state] goes on a struct or an enum")
            .to_compile_error()
            .into(),
    }
}

#[proc_macro_attribute]
pub fn test(args: TokenStream, item: TokenStream) -> TokenStream {
    let install: syn::Path = if args.is_empty() {
        syn::parse_quote!(crate::install)
    } else {
        let parsed = syn::parse::Parser::parse(
            |input: syn::parse::ParseStream<'_>| {
                let key: syn::Ident = input.parse()?;
                if key != "install" {
                    return Err(syn::Error::new_spanned(key, "expected `install = path`"));
                }
                input.parse::<syn::Token![=]>()?;
                input.parse::<syn::Path>()
            },
            args,
        );
        match parsed {
            Ok(path) => path,
            Err(error) => return error.to_compile_error().into(),
        }
    };
    let function = parse_macro_input!(item as syn::ItemFn);
    let name = &function.sig.ident;
    let attributes = &function.attrs;
    let inputs = &function.sig.inputs;
    let output = &function.sig.output;
    let body = &function.block;
    if inputs.len() != 1 {
        return syn::Error::new_spanned(
            &function.sig,
            "an #[asterune::test] takes the game: fn name(game: &mut TestGame)",
        )
        .to_compile_error()
        .into();
    }
    quote::quote! {
        #[test]
        #(#attributes)*
        fn #name() #output {
            fn body(#inputs) #output #body
            let mut game = ::asterune::testing::TestGame::new(#install);
            body(&mut game)
        }
    }
    .into()
}

#[proc_macro_attribute]
pub fn api(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(args as Args);
    let mut block = parse_macro_input!(item as ItemImpl);
    match expand(&args, &mut block) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn expand(args: &Args, block: &mut ItemImpl) -> syn::Result<Tokens> {
    let class = args.class.value();
    let family = args.family.value();
    let read = &args.read;
    let Type::Path(self_type) = &*block.self_ty else {
        return Err(syn::Error::new_spanned(
            &block.self_ty,
            "#[api] goes on an impl of a named type",
        ));
    };
    let write = self_type
        .path
        .segments
        .last()
        .map(|segment| segment.ident.clone())
        .expect("a type has a name");
    let mut descriptors = Vec::new();
    let mut recipe = Vec::new();
    let mut reflected = Vec::new();
    for item in &mut block.items {
        let ImplItem::Fn(method) = item else { continue };
        let Some(position) = method
            .attrs
            .iter()
            .position(|attribute| attribute.path().is_ident("api"))
        else {
            continue;
        };
        let attribute = method.attrs.remove(position);
        let member = member_args(&attribute)?;
        if let Some(name) = &member.event {
            let (descriptor, step) = expand_event(&class, &write, method, name, &member)?;
            descriptors.push(descriptor);
            recipe.push(step);
            if let Some(entry) = &member.reflect {
                reflected.push(entry.clone());
            }
            continue;
        }
        if let Some(name) = &member.method {
            let (descriptor, step) = expand_method(&class, &write, method, name, &member)?;
            descriptors.push(descriptor);
            recipe.push(step);
            if let Some(entry) = &member.reflect {
                reflected.push(entry.clone());
            }
            continue;
        }
        if member.read_only && member.get.is_none() {
            let (descriptor, step) = expand_read_only(&class, &write, method, &member)?;
            descriptors.push(descriptor);
            recipe.push(step);
            if let Some(entry) = &member.reflect {
                reflected.push(entry.clone());
            }
            continue;
        }
        let setter = method.sig.ident.clone();
        let value = method
            .sig
            .inputs
            .iter()
            .find_map(|input| match input {
                FnArg::Typed(typed) => Some((*typed.ty).clone()),
                FnArg::Receiver(_) => None,
            })
            .ok_or_else(|| {
                syn::Error::new_spanned(&method.sig, "a property setter takes its value")
            })?;
        let value_type = match &member.value_type {
            Some(name) => name.value(),
            None => astra_type(&value)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        &value,
                        "the Astra type of this value is not known: add `ty = \"...\"`",
                    )
                })?
                .to_owned(),
        };
        let astra = member.property.as_ref().expect("a property").value();
        let id = format!("{class}.{astra}");
        let doc = docs(&method.attrs);
        let rust = format!("{write}::{setter}");
        let (writable, replicated, changed) = (!member.read_only, member.replicate, member.changed);
        descriptors.push(quote! {
            ::asterune_api_meta::Member {
                id: #id,
                astra: #astra,
                kind: ::asterune_api_meta::Kind::Property {
                    value_type: #value_type,
                    writable: #writable,
                    replicated: #replicated,
                    changed: #changed,
                },
                docs: #doc,
                rust: #rust,
            }
        });
        if let Some(entry) = &member.reflect {
            reflected.push(entry.clone());
        }
        let get = member.get.as_ref().expect("a property's getter");
        recipe.push(quote! {
            $each!($($context)*; property #astra, #read::#get, #write::#setter);
        });
    }
    if descriptors.is_empty() {
        return Err(syn::Error::new_spanned(
            &block.self_ty,
            "#[api] found no `#[api(...)]` methods",
        ));
    }
    let snake = family.replace('.', "_");
    let constant = format_ident!("{}", snake.to_uppercase());
    let recipe_name = format_ident!("{}", snake);
    let exported_recipe = format_ident!("__asterune_recipe_{snake}");
    let doc = format!("Metadata for the `{family}` API family.");
    let recipe_doc = format!(
        "Registers the `{family}` API. Invokes `$each!(context; property \"Name\", Read::get, Write::set)` once per property and `$each!(context; method \"Name\", |view, (args,)| call, (ArgTypes,), Return)` once per method. Import the declared read and write types at the call site."
    );
    let reflection = if reflected.is_empty() {
        quote! {}
    } else {
        let name = format_ident!("{}_reflection", snake);
        let doc =
            format!("Returns reflection entries for class `id` in `{family}` declaration order.");
        quote! {
            #[doc = #doc]
            #[allow(unused_variables)]
            pub(crate) fn #name(
                id: crate::instance::ClassId,
            ) -> ::std::vec::Vec<crate::reflection::MemberDescriptor> {
                #[allow(unused_imports)]
                use crate::reflection::declare::*;
                ::std::vec![#(#reflected),*]
            }
        }
    };
    let recipe = defining_crate_paths(recipe.into_iter().collect());
    Ok(quote! {
        #block

        #reflection

        #[doc = #doc]
        pub const #constant: ::asterune_api_meta::Family = ::asterune_api_meta::Family {
            name: #family,
            class: #class,
            members: &[#(#descriptors),*],
        };

        #[doc = #recipe_doc]
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #exported_recipe {
            ($each:path, $($context:tt)*) => {
                #recipe
            };
        }

        #[allow(unused_imports)]
        pub use #exported_recipe as #recipe_name;
    })
}

fn defining_crate_paths(tokens: Tokens) -> Tokens {
    let mut input = tokens.into_iter().peekable();
    let mut output = Tokens::new();
    while let Some(token) = input.next() {
        match token {
            TokenTree::Group(group) => {
                let mut rewritten =
                    Group::new(group.delimiter(), defining_crate_paths(group.stream()));
                rewritten.set_span(group.span());
                output.extend([TokenTree::Group(rewritten)]);
            }
            TokenTree::Ident(ident)
                if ident == "crate"
                    && matches!(input.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ':') =>
            {
                output.extend(quote_spanned!(ident.span()=> $crate));
            }
            token => output.extend([token]),
        }
    }
    output
}

mod astra_type;

#[proc_macro_derive(AstraType, attributes(astra))]
pub fn derive_astra_type(input: TokenStream) -> TokenStream {
    astra_type::derive(parse_macro_input!(input as syn::DeriveInput)).into()
}

#[proc_macro_attribute]
pub fn astra_export(args: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as syn::ItemFn);
    let mut exported = function.sig.ident.to_string();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let value: syn::LitStr = meta.value()?.parse()?;
            exported = value.value();
            Ok(())
        } else {
            Err(meta.error("astra_export takes only name = \"...\""))
        }
    });
    parse_macro_input!(args with parser);
    astra_export_tokens(&function, &exported)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn astra_export_tokens(
    function: &syn::ItemFn,
    exported: &str,
) -> syn::Result<proc_macro2::TokenStream> {
    use quote::quote;
    let ident = &function.sig.ident;
    if !function.sig.generics.params.is_empty() || function.sig.asyncness.is_some() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "an Astra export is a plain, non-generic, non-async fn",
        ));
    }
    let krate = quote!(::asterune_luau_native);
    let mut takes = Vec::new();
    let mut passes = Vec::new();
    let mut types = Vec::new();
    let mut takes_game = false;
    for (index, input) in function.sig.inputs.iter().enumerate() {
        let syn::FnArg::Typed(typed) = input else {
            return Err(syn::Error::new_spanned(
                input,
                "an Astra export takes no self",
            ));
        };
        if let syn::Type::Reference(reference) = typed.ty.as_ref()
            && let syn::Type::Path(path) = reference.elem.as_ref()
            && path
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "Game")
        {
            if reference.mutability.is_none() || takes_game {
                return Err(syn::Error::new_spanned(
                    &typed.ty,
                    "an Astra export takes the game once, as &mut Game",
                ));
            }
            takes_game = true;
            passes.push(quote!(
                __game
                    .as_mut()
                    .map(|game| &mut **game)
                    .ok_or_else(|| ::std::format!("{} needs the game", #exported))?
            ));
            continue;
        }
        let name = match typed.pat.as_ref() {
            syn::Pat::Ident(pat) => pat.ident.to_string(),
            _ => format!("arg{}", index + 1),
        };
        let local = quote::format_ident!("__arg{}", index);
        let (owned, borrow): (proc_macro2::TokenStream, bool) = match typed.ty.as_ref() {
            syn::Type::Reference(reference) => match reference.elem.as_ref() {
                syn::Type::Path(path) if path.path.is_ident("str") => {
                    (quote!(::std::string::String), true)
                }
                syn::Type::Slice(slice)
                    if quote!(#slice).to_string().replace(' ', "") == "[u8]" =>
                {
                    (quote!(#krate::Buffer), true)
                }
                _ => {
                    return Err(syn::Error::new_spanned(
                        &typed.ty,
                        "an Astra export borrows only &str and &[u8]",
                    ));
                }
            },
            ty => (quote!(#ty), false),
        };
        takes.push(quote!(let #local: #owned = __args.next(#name)?;));
        passes.push(if borrow {
            if owned.to_string().contains("Buffer") {
                quote!(&#local.0)
            } else {
                quote!(&#local)
            }
        } else {
            quote!(#local)
        });
        types.push(quote!(
            format!("{}: {}", #name, <#owned as #krate::FromAstra>::astra_type())
        ));
    }
    let returns = match &function.sig.output {
        syn::ReturnType::Default => quote!(()),
        syn::ReturnType::Type(_, ty) => quote!(#ty),
    };
    Ok(quote! {
        #function

        const _: () = {
            #[allow(unused_mut, unused_variables)]
            fn __call(mut __game: ::std::option::Option<&mut #krate::Game<'_>>, __values: &[#krate::Value]) -> ::std::result::Result<#krate::Value, ::std::string::String> {
                let mut __args = #krate::Args::new(__values, #exported);
                #(#takes)*
                __args.finish()?;
                #krate::IntoResult::into_result(#ident(#(#passes),*))
            }
            fn __signature() -> ::std::string::String {
                let __args: ::std::vec::Vec<::std::string::String> = vec![#(#types),*];
                format!("({}) -> {}", __args.join(", "), <#returns as #krate::IntoResult>::astra_type())
            }
            #krate::inventory::submit! {
                #krate::Export { name: #exported, signature: __signature, game: #takes_game, call: __call }
            }
        };
    })
}

fn receiver_mutable(receiver: &syn::Receiver) -> bool {
    receiver.mutability.is_some()
        || matches!(receiver.kind, syn::ReceiverKind::Reference(_, _, Some(_)))
}

#[cfg(test)]
mod tests {
    use super::receiver_mutable;

    fn receiver(signature: syn::Signature) -> syn::Receiver {
        match signature.inputs.first() {
            Some(syn::FnArg::Receiver(receiver)) => receiver.clone(),
            _ => panic!("no receiver"),
        }
    }

    #[test]
    fn receiver_mutable_by_kind() {
        assert!(!receiver_mutable(&receiver(syn::parse_quote!(fn f(&self)))));
        assert!(!receiver_mutable(&receiver(
            syn::parse_quote!(fn f(&'a self))
        )));
        assert!(receiver_mutable(&receiver(
            syn::parse_quote!(fn f(&mut self))
        )));
        assert!(receiver_mutable(&receiver(
            syn::parse_quote!(fn f(&'a mut self))
        )));
        assert!(receiver_mutable(&receiver(
            syn::parse_quote!(fn f(mut self))
        )));
    }
}
