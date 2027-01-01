use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::{Attribute, Data, DeriveInput, Expr, ExprLit, Fields, Lit, Meta};

#[derive(Default)]
struct Attrs {
    rename: Option<String>,
    rename_all: Option<String>,
    tag: Option<String>,
    skip: bool,
    id: Option<String>,
    refused: Option<&'static str>,
}

fn string(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) => Some(text.value()),
        _ => None,
    }
}

fn attrs(list: &[Attribute]) -> Attrs {
    let mut out = Attrs::default();
    for attr in list {
        let path = attr.path();
        if !(path.is_ident("serde") || path.is_ident("astra")) {
            continue;
        }
        let astra = path.is_ident("astra");
        let _ = attr.parse_nested_meta(|meta| {
            let name = meta
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            match (astra, name.as_str()) {
                (false, "rename" | "rename_all" | "tag") => {
                    let value: Expr = meta.value()?.parse()?;
                    let value = string(&value);
                    match name.as_str() {
                        "rename" => out.rename = value,
                        "rename_all" => out.rename_all = value,
                        _ => out.tag = value,
                    }
                }
                (false, "skip" | "skip_serializing") => out.skip = true,
                (false, "untagged") => out.refused = Some("untagged enums"),
                (false, "flatten") => out.refused = Some("flattened fields"),
                (false, "content") => out.refused = Some("adjacently tagged enums"),
                (true, "id") => {
                    let value: Expr = meta.value()?.parse()?;
                    out.id = string(&value);
                }
                _ => {
                    if meta.input.peek(syn::Token![=]) {
                        let _: Expr = meta.value()?.parse()?;
                    }
                }
            }
            Ok(())
        });
    }
    out
}

fn doc(list: &[Attribute]) -> String {
    let mut lines = Vec::new();
    for attr in list {
        if let Meta::NameValue(value) = &attr.meta
            && value.path.is_ident("doc")
            && let Some(text) = string(&value.value)
        {
            lines.push(text.trim().to_owned());
        }
    }
    lines.join("\n")
}

fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in name.split('_').filter(|part| !part.is_empty()) {
        let mut current = String::new();
        for ch in part.chars() {
            if ch.is_uppercase() && !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            current.extend(ch.to_lowercase());
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

fn renamed(name: &str, rule: Option<&str>) -> String {
    let parts = words(name);
    let capital = |word: &String| {
        let mut chars = word.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect::<String>())
            .unwrap_or_default()
    };
    match rule {
        Some("camelCase") => parts
            .iter()
            .enumerate()
            .map(|(index, word)| {
                if index == 0 {
                    word.clone()
                } else {
                    capital(word)
                }
            })
            .collect(),
        Some("PascalCase") => parts.iter().map(capital).collect(),
        Some("snake_case") => parts.join("_"),
        Some("lowercase") => parts.concat(),
        Some("kebab-case") => parts.join("-"),
        _ => name.to_owned(),
    }
}

fn refuse(what: &str) -> Tokens {
    let message = format!("AstraType cannot describe {what}: Astra would not read them exactly");
    quote!(compile_error!(#message);)
}

fn fields(fields: &Fields, rule: Option<&str>) -> Result<Vec<Tokens>, Tokens> {
    let Fields::Named(named) = fields else {
        return match fields {
            Fields::Unit => Ok(Vec::new()),
            _ => Err(refuse("tuple fields")),
        };
    };
    let mut out = Vec::new();
    for field in &named.named {
        let attrs = attrs(&field.attrs);
        if let Some(what) = attrs.refused {
            return Err(refuse(what));
        }
        if attrs.skip {
            continue;
        }
        let ident = field.ident.as_ref().expect("named").to_string();
        let ident = ident.trim_start_matches("r#").to_owned();
        let name = attrs.rename.unwrap_or_else(|| renamed(&ident, rule));
        let doc = doc(&field.attrs);
        let ty = &field.ty;
        let shape = match attrs.id {
            Some(id) => quote!(::asterune_luau_contract::Shape::Id(#id)),
            None => quote!(<#ty as ::asterune_luau_contract::AstraType>::shape(registry)),
        };
        out.push(quote!(::asterune_luau_contract::Field { name: #name, shape: #shape, doc: #doc }));
    }
    Ok(out)
}

pub(crate) fn derive(input: DeriveInput) -> Tokens {
    let item = attrs(&input.attrs);
    if let Some(what) = item.refused {
        return refuse(what);
    }
    let ident = &input.ident;
    let name = ident.to_string();
    let doc = doc(&input.attrs);
    let rule = item.rename_all.as_deref();
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let body = match &input.data {
        Data::Struct(data) => {
            if let Some(id) = &item.id {
                quote!(::asterune_luau_contract::Shape::Id(#id))
            } else {
                match fields(&data.fields, rule) {
                    Ok(list) => quote! {
                        registry.declare(#name, |registry| ::asterune_luau_contract::Declaration::Record {
                            doc: #doc,
                            fields: vec![#(#list),*],
                        })
                    },
                    Err(error) => return error,
                }
            }
        }
        Data::Enum(data) => {
            let units = data
                .variants
                .iter()
                .all(|variant| matches!(variant.fields, Fields::Unit));
            match (&item.tag, units) {
                (None, true) => {
                    let values: Vec<String> = data
                        .variants
                        .iter()
                        .map(|variant| {
                            attrs(&variant.attrs)
                                .rename
                                .unwrap_or_else(|| renamed(&variant.ident.to_string(), rule))
                        })
                        .collect();
                    quote! {
                        registry.declare(#name, |_| ::asterune_luau_contract::Declaration::Enum {
                            doc: #doc,
                            values: vec![#(#values),*],
                        })
                    }
                }
                (None, false) => {
                    return refuse(
                        "externally tagged enums with data (add #[serde(tag = \"kind\")])",
                    );
                }
                (Some(tag), _) => {
                    let mut variants = Vec::new();
                    for variant in &data.variants {
                        let own = attrs(&variant.attrs);
                        let value = own
                            .rename
                            .unwrap_or_else(|| renamed(&variant.ident.to_string(), rule));
                        let own_rule = own.rename_all.as_deref();
                        match fields(&variant.fields, own_rule) {
                            Ok(list) => variants.push(quote!((#value, vec![#(#list),*]))),
                            Err(error) => return error,
                        }
                    }
                    quote! {
                        registry.declare(#name, |registry| ::asterune_luau_contract::Declaration::Union {
                            doc: #doc,
                            tag: #tag,
                            variants: vec![#(#variants),*],
                        })
                    }
                }
            }
        }
        Data::Union(_) => return refuse("Rust unions"),
    };
    quote! {
        impl #impl_generics ::asterune_luau_contract::AstraType for #ident #type_generics #where_clause {
            fn shape(registry: &mut ::asterune_luau_contract::Registry) -> ::asterune_luau_contract::Shape {
                let _ = &registry;
                #body
            }
        }
    }
}
