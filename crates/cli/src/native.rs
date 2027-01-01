use std::path::Path;

use anyhow::{Context, Result};
use asterune_build::native::astra_modules;
use asterune_game_core::capabilities::{Capabilities, Capability};

use crate::args::Matches;
use crate::project::{self, shown};
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::{outln, say};

pub fn run(m: &Matches) -> Result<()> {
    let dir = m.project_dir(false);
    match (m.sub(), m.positionals.as_slice()) {
        ("new", [name]) => new(&dir, name),
        ("build", []) => {
            let desktop = m
                .value("target")
                .filter(|key| *key != "host")
                .map(|key| {
                    asterune_build::native::desktop::Desktop::parse(key).with_context(|| {
                        format!("--target needs host or a desktop platform, not {key:?}")
                    })
                })
                .transpose()?;
            crate::game::build_astra_modules(&dir, desktop, m.has("json")).map(drop)
        }
        ("list", []) => list(&dir, m.has("json")),
        (sub, _) => unreachable!("the table gives native {sub} no such arguments"),
    }
}

fn new(dir: &Path, name: &str) -> Result<()> {
    let (path, mut json, _) = project::manifest(dir)?;
    let module = astra_modules::create(dir, name)?;
    let mut capabilities: Capabilities = match json.pointer("/app/capabilities") {
        Some(given) => serde_json::from_value(given.clone())
            .with_context(|| format!("{}: app.capabilities", path.display()))?,
        None => Capabilities::default(),
    };
    let turned_on = !capabilities.allows(Capability::NativeModules);
    if turned_on {
        capabilities = capabilities.with(Capability::NativeModules);
        if !json["app"].is_object() {
            json["app"] = serde_json::json!({});
        }
        json["app"]["capabilities"] = serde_json::to_value(&capabilities)?;
        std::fs::write(
            &path,
            asterune_game_core::layout::manifest::manifest_text(&json),
        )
        .with_context(|| path.display().to_string())?;
    }
    say!(
        "{}",
        widgets::status(Status::Ok, &format!("Made {}", shown(&module)))
    );
    if turned_on {
        say!(
            "{}",
            widgets::hint("NativeModules is now on (Project Settings → Capabilities)")
        );
    }
    say!(
        "{}",
        widgets::hint(&format!(
            "scripts load it with require(\"@native/{name}\"); `asterune native build` builds it"
        ))
    );
    Ok(())
}

fn list(dir: &Path, json: bool) -> Result<()> {
    let sources = astra_modules::discover(dir)?;
    let built = astra_modules::read_list(dir);
    if json {
        let rows: Vec<serde_json::Value> = sources
            .iter()
            .map(|source| {
                let module = built.iter().find(|module| module.name == source.name);
                serde_json::json!({
                    "name": source.name,
                    "dir": source.dir,
                    "library": module.map(|module| &module.library),
                    "astraType": module.and_then(|module| module.astra_type.as_ref()),
                })
            })
            .collect();
        outln!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if sources.is_empty() {
        say!(
            "{}",
            widgets::hint("no native modules: `asterune native new <name>` makes one")
        );
        return Ok(());
    }
    for source in &sources {
        match built.iter().find(|module| module.name == source.name) {
            Some(module) => say!(
                "  {} {}  {}",
                widgets::status_glyph(Status::Ok),
                style::name(&source.name),
                style::muted(module.astra_type.as_deref().unwrap_or("")),
            ),
            None => say!(
                "  {} {}  {}",
                widgets::status_glyph(Status::Warn),
                style::name(&source.name),
                style::muted("not built yet"),
            ),
        }
    }
    Ok(())
}
