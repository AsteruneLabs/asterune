use std::ffi::OsString;

use crate::i18n::languages::registry;
use crate::i18n::{self, catalog, extract};
use anyhow::{Result, bail};

pub fn i18n(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let command = args
        .next()
        .and_then(|value| value.into_string().ok())
        .unwrap_or_else(|| "stats".to_owned());
    let rest: Vec<String> = args.filter_map(|value| value.into_string().ok()).collect();
    match command.as_str() {
        "extract" => run_extract(),
        "check" => check(&rest),
        "stats" => stats(),
        "audit" => audit(&rest),
        other => bail!("unknown i18n command {other:?} (extract, check, stats, audit)"),
    }
}

fn run_extract() -> Result<()> {
    let scanned = extract::scan();
    for problem in &scanned.problems {
        eprintln!("{problem}");
    }
    if !scanned.problems.is_empty() {
        bail!(
            "{} translation error(s); catalogs not written",
            scanned.problems.len()
        );
    }
    let pruned = extract::write(&scanned)?;
    println!(
        "{} strings in {}",
        scanned.entries.len(),
        extract::locales_dir().join("en").display()
    );
    for (code, count) in pruned {
        println!("pruned {count} obsolete strings from locales/{code}/");
    }
    Ok(())
}

fn source_catalog(code: &str, user: Option<&std::path::Path>) -> (catalog::Catalog, Vec<String>) {
    let (source, mut problems) = catalog::read_directory(&extract::locales_dir().join(code), code);
    let (source, overrides) = catalog::with_overrides(source, user);
    problems.extend(overrides);
    (source, problems)
}

fn check(codes: &[String]) -> Result<()> {
    let user = catalog::user_dir();
    for code in codes {
        if registry().get(code).is_none() {
            bail!("unknown language code {code:?}");
        }
    }
    let (english, source_problems) =
        catalog::read_directory(&extract::locales_dir().join("en"), "en");
    let mut total = source_problems.len();
    for problem in source_problems {
        println!("en: {problem}");
    }
    for language in &registry().languages {
        if language.pseudo {
            continue;
        }
        if language.code != "en" && !codes.is_empty() && !codes.contains(&language.code) {
            continue;
        }
        let (own, unreadable) = source_catalog(&language.code, user.as_deref());
        for problem in unreadable {
            println!("{}: {problem}", language.code);
            total += 1;
        }
        for problem in i18n::check_catalog(language, &own, &english) {
            println!("{}: {problem}", language.code);
            total += 1;
        }
    }
    if total > 0 {
        bail!("{total} problems");
    }
    println!("no problems");
    Ok(())
}

fn stats() -> Result<()> {
    let user = catalog::user_dir();
    let (english, source_problems) = source_catalog("en", user.as_deref());
    let mut problems = source_problems;
    for language in &registry().languages {
        if language.pseudo {
            continue;
        }
        let (own, found) = source_catalog(&language.code, user.as_deref());
        problems.extend(found);
        let (translated, total) = if language.code == "en" {
            let total = english.entries().count();
            (total, total)
        } else {
            catalog::coverage(&own, &english)
        };
        let percent = if total == 0 {
            100.0
        } else {
            translated as f64 * 100.0 / total as f64
        };
        println!(
            "{:<8} {:<28} {:>6.1}%  {translated}/{total}",
            language.code, language.name, percent
        );
    }
    if let Some(user) = user {
        println!("\nUser translation overrides: {}", user.display());
    }
    problems.sort();
    problems.dedup();
    for problem in &problems {
        eprintln!("{problem}");
    }
    if !problems.is_empty() {
        bail!("{} catalog problems", problems.len());
    }
    Ok(())
}

fn audit(filter: &[String]) -> Result<()> {
    let scanned = extract::scan();
    let loose = filter.iter().any(|part| part == "--loose");
    let filter: Vec<&String> = filter.iter().filter(|part| *part != "--loose").collect();
    let findings = if loose {
        let mut all = scanned.untranslated.clone();
        all.extend(scanned.loose.iter().cloned());
        all.sort();
        all.dedup_by(|a, b| a.file == b.file && a.line == b.line);
        all
    } else {
        scanned.untranslated.clone()
    };
    let mut shown = 0;
    for finding in &findings {
        if !filter.is_empty()
            && !filter
                .iter()
                .any(|part| finding.file.contains(part.as_str()))
        {
            continue;
        }
        println!("{finding}");
        shown += 1;
    }
    println!("{shown} untranslated");
    Ok(())
}
