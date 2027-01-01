use anyhow::{Result, bail};

use crate::args::{self, Cmd, Flag, GLOBAL_FLAGS, Values};
use crate::spec::COMMANDS;
use crate::{outln, project};

const FILES: &str = "__asterune_files__";

pub fn templates() -> Vec<(String, String)> {
    asterune_game_core::layout::templates::TEMPLATES
        .iter()
        .map(|template| {
            (
                template.id.to_owned(),
                crate::new::template_about(template.id).to_owned(),
            )
        })
        .collect()
}

pub fn sessions() -> Vec<(String, String)> {
    asterune_game_core::live_settings::sessions()
        .into_iter()
        .map(|session| {
            (
                session.pid.to_string(),
                format!("{} {}", session.role, session.place),
            )
        })
        .collect()
}

pub fn categories() -> Vec<(String, String)> {
    let mut seen = vec![("runtime".to_owned(), "the composition".to_owned())];
    for spec in asterune_game_core::project_settings::SCHEMA {
        if !spec.user && !seen.iter().any(|(category, _)| category == spec.category) {
            seen.push((spec.category.to_owned(), String::new()));
        }
    }
    seen
}

pub fn settings() -> Vec<(String, String)> {
    let mut out = vec![
        ("runtime.language".to_owned(), "rust or astra".to_owned()),
        (
            "runtime.preset".to_owned(),
            "headless, basic-3d, standard-3d or full".to_owned(),
        ),
    ];
    out.extend(
        asterune_game_core::project_settings::SCHEMA
            .iter()
            .filter(|spec| !spec.user)
            .map(|spec| (spec.id.to_owned(), first_sentence(spec.docs))),
    );
    out
}

fn first_sentence(text: &str) -> String {
    let line = text.split(". ").next().unwrap_or(text);
    line.chars().take(70).collect()
}

pub fn module_targets() -> Vec<(String, String)> {
    asterune_build::Target::ALL
        .iter()
        .map(|target| (target.id().to_owned(), String::new()))
        .collect()
}

pub fn modules() -> Vec<(String, String)> {
    asterune_build::Module::ALL
        .iter()
        .filter(|module| module.group() != asterune_build::Group::Core)
        .map(|module| (module.id().to_owned(), module.summary().to_owned()))
        .collect()
}

pub fn template_presets() -> Vec<(String, String)> {
    asterune_build::templates::PRESETS
        .iter()
        .map(|preset| (preset.id().to_owned(), String::new()))
        .collect()
}

pub fn engine_packages() -> Vec<(String, String)> {
    asterune_game_core::packages::store::bundled_names()
        .into_iter()
        .map(|name| (name.to_string(), "an engine package".to_owned()))
        .collect()
}

pub fn packages() -> Vec<(String, String)> {
    let root = project::find_root();
    asterune_game_core::packages::Lock::read(&root)
        .ok()
        .flatten()
        .map(|lock| {
            lock.packages
                .into_iter()
                .map(|package| (package.name.to_string(), package.version.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn shaders() -> Vec<(String, String)> {
    asterune_shaders::builtins()
        .iter()
        .map(|(id, _)| {
            let full = asterune_shaders::project::full(id);
            let bare = full.strip_prefix("builtin://").unwrap_or(&full).to_owned();
            (bare, String::new())
        })
        .collect()
}

pub fn command_names() -> Vec<(String, String)> {
    names_of(COMMANDS)
}

fn names_of(commands: &[Cmd]) -> Vec<(String, String)> {
    args::visible(commands)
        .map(|cmd| (cmd.name.to_owned(), cmd.summary.to_owned()))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Candidates {
    Words(Vec<(String, String)>),
    Files,
}

fn values(values: &Values) -> Candidates {
    match values {
        Values::Any => Candidates::Words(Vec::new()),
        Values::Path => Candidates::Files,
        Values::Fixed(known) => Candidates::Words(
            known
                .iter()
                .map(|(id, about)| ((*id).to_owned(), (*about).to_owned()))
                .collect(),
        ),
        Values::Dynamic(list) => Candidates::Words(list()),
    }
}

fn all_flags<'a>(chain: &'a [&'a Cmd]) -> impl Iterator<Item = &'a Flag> {
    args::chain_flags(chain).chain(GLOBAL_FLAGS.iter())
}

fn flag_words(chain: &[&'static Cmd]) -> Vec<(String, String)> {
    all_flags(chain)
        .filter(|flag| !flag.hidden)
        .map(|flag| (format!("--{}", flag.long), flag.help.to_owned()))
        .collect()
}

pub fn candidates(before: &[String], current: &str) -> Candidates {
    let mut chain: Vec<&'static Cmd> = Vec::new();
    let mut positionals = 0;
    let mut expecting: Option<Values> = None;
    let mut after_dashes = false;
    for word in before {
        if expecting.take().is_some() {
            continue;
        }
        if after_dashes {
            continue;
        }
        if word == "--" {
            after_dashes = true;
            continue;
        }
        if word.starts_with("--") || (word.len() == 2 && word.starts_with('-')) {
            let flag = match word.strip_prefix("--") {
                Some(long) => all_flags(&chain).find(|flag| flag.long == long),
                None => {
                    let short = word.chars().nth(1);
                    all_flags(&chain).find(|flag| flag.short == short)
                }
            };
            if let Some(flag) = flag
                && flag.value.is_some()
            {
                expecting = Some(flag.values);
            }
            continue;
        }
        match chain.last() {
            None => match COMMANDS.iter().find(|cmd| cmd.is(word)) {
                Some(cmd) => chain.push(cmd),
                None => return Candidates::Words(Vec::new()),
            },
            Some(cmd) if !cmd.subs.is_empty() => match cmd.sub(word) {
                Some(sub) => chain.push(sub),
                None => return Candidates::Words(Vec::new()),
            },
            Some(_) => positionals += 1,
        }
    }
    if after_dashes {
        return Candidates::Files;
    }
    if let Some(expected) = expecting {
        return filtered(values(&expected), current);
    }
    if current.starts_with('-') {
        return filtered(Candidates::Words(flag_words(&chain)), current);
    }
    let Some(cmd) = chain.last() else {
        return filtered(Candidates::Words(command_names()), current);
    };
    if cmd.raw {
        return if cmd.name == "__complete" {
            Candidates::Words(Vec::new())
        } else {
            Candidates::Files
        };
    }
    if !cmd.subs.is_empty() {
        return filtered(Candidates::Words(names_of(cmd.subs)), current);
    }
    let arg = cmd
        .args
        .get(positionals)
        .or_else(|| cmd.args.last().filter(|arg| arg.many));
    match arg {
        Some(arg) => filtered(values(&arg.values), current),
        None => Candidates::Words(Vec::new()),
    }
}

fn filtered(candidates: Candidates, current: &str) -> Candidates {
    match candidates {
        Candidates::Files => Candidates::Files,
        Candidates::Words(words) => Candidates::Words(
            words
                .into_iter()
                .filter(|(word, _)| word.starts_with(current))
                .collect(),
        ),
    }
}

pub fn run_hidden(args: &[String]) -> Result<()> {
    let (Some(shell), Some(index)) = (args.first(), args.get(1)) else {
        bail!("usage: asterune __complete <shell> <index> <words...>");
    };
    let index: usize = index.parse().unwrap_or(0);
    let words = &args[2..];
    let current = words.get(index).map_or("", String::as_str);
    let before: Vec<String> = words
        .iter()
        .skip(1)
        .take(index.saturating_sub(1))
        .cloned()
        .collect();
    match candidates(&before, current) {
        Candidates::Files => {
            if matches!(shell.as_str(), "zsh" | "fish") {
                outln!("{FILES}");
            }
        }
        Candidates::Words(words) => {
            for (word, about) in words {
                let about = about.replace(['\t', '\n'], " ");
                match shell.as_str() {
                    "bash" => outln!("{word}"),
                    "zsh" => {
                        let word = word.replace(':', "\\:");
                        if about.is_empty() {
                            outln!("{word}");
                        } else {
                            outln!("{word}:{about}");
                        }
                    }
                    _ => {
                        if about.is_empty() {
                            outln!("{word}");
                        } else {
                            outln!("{word}\t{about}");
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

const BASH: &str = r#"# asterune tab completion for bash.
# Add to ~/.bashrc:  eval "$(asterune completions bash)"
_asterune() {
    local IFS=$'\n'
    COMPREPLY=($(asterune __complete bash "$COMP_CWORD" "${COMP_WORDS[@]}" 2>/dev/null))
}
complete -o default -o bashdefault -F _asterune asterune
"#;

const ZSH: &str = r#"#compdef asterune
# asterune tab completion for zsh.
# Save as _asterune in a folder on $fpath, or add to ~/.zshrc:
#   eval "$(asterune completions zsh)"
_asterune() {
    local -a reply
    reply=("${(@f)$(asterune __complete zsh $((CURRENT - 1)) "${words[@]}" 2>/dev/null)}")
    if [[ "${reply[1]}" == __asterune_files__ ]]; then
        _files
        return
    fi
    reply=(${reply:#})
    (( ${#reply} )) && _describe -t values asterune reply
}
if [[ "${funcstack[1]}" == _asterune ]]; then
    _asterune "$@"
else
    compdef _asterune asterune
fi
"#;

const FISH: &str = r#"# asterune tab completion for fish.
# Save as ~/.config/fish/completions/asterune.fish
function __asterune_complete
    set -l words (commandline -opc)
    set -l current (commandline -ct)
    set -l reply (asterune __complete fish (count $words) $words $current 2>/dev/null)
    if test "$reply[1]" = __asterune_files__
        __fish_complete_path $current
    else
        printf '%s\n' $reply
    end
end
complete -c asterune -f -a '(__asterune_complete)'
"#;

const POWERSHELL: &str = r#"# asterune tab completion for PowerShell.
# Add to $PROFILE:  asterune completions powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName asterune -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements |
        Where-Object { $_.Extent.StartOffset -lt $cursorPosition } |
        ForEach-Object { $_.ToString() })
    $index = if ($wordToComplete -eq '') { $words.Count } else { $words.Count - 1 }
    asterune __complete powershell $index @words 2>$null | ForEach-Object {
        $value, $description = $_ -split "`t", 2
        if (-not $description) { $description = $value }
        [System.Management.Automation.CompletionResult]::new($value, $value, 'ParameterValue', $description)
    }
}
"#;

pub fn script(shell: &str) -> Option<&'static str> {
    match shell {
        "bash" => Some(BASH),
        "zsh" => Some(ZSH),
        "fish" => Some(FISH),
        "powershell" | "pwsh" => Some(POWERSHELL),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(line: &str) -> Vec<String> {
        let mut words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let current = words.pop().unwrap_or_default();
        match candidates(&words, &current) {
            Candidates::Words(words) => words.into_iter().map(|(word, _)| word).collect(),
            Candidates::Files => vec!["<files>".into()],
        }
    }

    #[test]
    fn commands_subcommands_flags_and_values_complete() {
        assert!(complete("bu").contains(&"build".to_owned()));
        assert!(!complete("").contains(&"__complete".to_owned()), "hidden");
        assert_eq!(complete("package ad"), ["add"]);
        assert!(complete("build --r").contains(&"--role".to_owned()));
        assert_eq!(complete("build --role c"), ["client"]);
        assert_eq!(complete("build -r o"), ["offline"]);
        assert!(complete("new --template ").contains(&"first-person".to_owned()));
        assert!(
            complete("config set Physics.")
                .iter()
                .all(|id| id.starts_with("Physics."))
        );
        assert!(complete("modules explain ").contains(&"render".to_owned()));
        assert_eq!(complete("build "), ["<files>"], "the folder");
        assert_eq!(complete("run -- "), ["<files>"], "the game's own");
        assert!(complete("completions ").contains(&"zsh".to_owned()));
        assert!(complete("config list --dir ").contains(&"<files>".to_owned()));
        assert!(complete("--color a").contains(&"auto".to_owned()));
        assert!(complete("-q bu").contains(&"build".to_owned()));
    }

    #[test]
    fn every_shell_has_script() {
        for shell in ["bash", "zsh", "fish", "powershell"] {
            assert!(script(shell).unwrap().contains("asterune __complete"));
        }
    }
}
