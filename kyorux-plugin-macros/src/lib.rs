use proc_macro::TokenStream;
use quote::quote;
use syn::{ImplItem, ItemImpl, LitInt, LitStr, parse::Parser, parse_macro_input};

const WIT: &str = include_str!("../../wit/plugin.wit");

/// Export the implemented phases. Schema paths are relative to Cargo.toml.
#[proc_macro_attribute]
pub fn plugin(args: TokenStream, input: TokenStream) -> TokenStream {
    let implementation = parse_macro_input!(input as ItemImpl);
    expand(args, implementation).unwrap_or_else(|error| error.into_compile_error().into())
}

fn expand(args: TokenStream, implementation: ItemImpl) -> syn::Result<TokenStream> {
    let (mut name, mut version, mut priority, mut schema) = (None, None, None, None);
    syn::meta::parser(|meta| {
        if meta.path.is_ident("name") && name.is_none() {
            name = Some(meta.value()?.parse::<LitStr>()?);
        } else if meta.path.is_ident("version") && version.is_none() {
            version = Some(meta.value()?.parse::<LitStr>()?);
        } else if meta.path.is_ident("priority") && priority.is_none() {
            priority = Some(meta.value()?.parse::<LitInt>()?);
        } else if meta.path.is_ident("schema") && schema.is_none() {
            schema = Some(meta.value()?.parse::<LitStr>()?);
        } else {
            return Err(meta.error("unknown or duplicate plugin attribute"));
        }
        Ok(())
    })
    .parse(args)?;

    let ty = &implementation.self_ty;
    let missing = |attr| syn::Error::new_spanned(ty, format!("missing plugin attribute `{attr}`"));
    let name = name.ok_or_else(|| missing("name"))?;
    let version = version.ok_or_else(|| missing("version"))?;
    let priority = priority
        .ok_or_else(|| missing("priority"))?
        .base10_parse::<i32>()?;
    let schema = schema.ok_or_else(|| missing("schema"))?;
    if !kyorux_plugin_check::valid_name(&name.value()) {
        return Err(syn::Error::new_spanned(
            name,
            "name must contain only lowercase letters, digits and hyphens",
        ));
    }
    let dir = std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo package directory");
    if !std::path::Path::new(&dir).join(schema.value()).is_file() {
        return Err(syn::Error::new_spanned(
            &schema,
            format!("schema file not found: {}", schema.value()),
        ));
    }

    let mut features = Vec::new();
    let mut methods = Vec::new();
    for item in &implementation.items {
        let ImplItem::Fn(method) = item else { continue };
        let phase = method.sig.ident.to_string();
        let adapter = match phase.as_str() {
            "access" => quote! {
                fn access(data: Snapshot) -> u64 {
                    INSTANCE.with(|p| p.access(data))
                }

                fn access_outcome() -> Option<Outcome> {
                    INSTANCE.with(Instance::access_outcome)
                }
            },
            "header_filter" => quote! {
                fn header_filter() -> Result<Batch, String> {
                    INSTANCE.with(|p| p.header_filter())
                }
            },
            "body_filter" => quote! {
                fn body_filter(chunk: Vec<u8>, eof: bool) -> Result<(Batch, Option<Vec<u8>>), String> {
                    INSTANCE.with(|p| p.body_filter(&chunk, eof))
                }
            },
            "log" => quote! {
                fn log(details: LogInfo) {
                    INSTANCE.with(|p| p.log(&details))
                }
            },
            _ => continue,
        };
        features.push(phase.replace('_', "-"));
        methods.push(adapter);
    }

    Ok(quote! {
        #implementation
        #[cfg(target_arch = "wasm32")]
        type __KyoruxAuthor = #ty;

        #[cfg(target_arch = "wasm32")]
        mod __kyorux_plugin {
            use ::kyorux_plugin::guest::{Instance, wit_bindgen};

            // The canonical ABI flattens the snapshot into nine arguments.
            #[allow(unsafe_code, clippy::too_many_arguments)]
            mod abi {
                use super::{Component, wit_bindgen};
                wit_bindgen::generate!({
                    inline: #WIT,
                    world: "plugin",
                    features: [#(#features),*],
                    runtime_path: "::kyorux_plugin::guest::wit_bindgen::rt",
                    with: {
                        "kyorux:plugin/types@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::types,
                        "kyorux:plugin/request@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::request,
                        "kyorux:plugin/runtime@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::runtime,
                        "kyorux:plugin/response@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::response,
                        "kyorux:plugin/consumers@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::consumers,
                        "kyorux:plugin/counters@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::counters,
                        "kyorux:plugin/http@0.1.0": ::kyorux_plugin::bindings::kyorux::plugin::http,
                    },
                });
                export!(Component);
            }

            std::thread_local! {
                static INSTANCE: Instance<super::__KyoruxAuthor> = {
                    std::panic::set_hook(Box::new(|info| {
                        let reason = info.payload_as_str().unwrap_or("guest panic");
                        if let Some(location) = info.location() {
                            ::kyorux_plugin::log::error(&format!("{location}: {reason}"));
                        } else {
                            ::kyorux_plugin::log::error(reason);
                        }
                    }));
                    Instance::default()
                };
            }

            struct Component;
            use abi::*;
            impl Guest for Component {
                fn describe() -> Info {
                    Info {
                        contract: "0.1.0".into(),
                        name: #name.into(),
                        version: #version.into(),
                        priority: #priority,
                        schema: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #schema)).into(),
                        plan: INSTANCE.with(Instance::plan),
                    }
                }

                fn configure(json: String) -> Result<(), Vec<ConfigError>> {
                    INSTANCE.with(|p| p.configure(&json))
                }

                #(#methods)*
            }
        }
    }.into())
}
