//! `dots init`: set up this machine once.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::{App, load_manifest, print_link, repo_dir, with_terminal};
use crate::config::{self, Config};
use crate::git::{self, Git};
use crate::linker::{LinkOpts, OnConflict};
use crate::manifest::{self, CONFIGS_DIR, MANIFEST, configs_dir};
use crate::ui;
use crate::util::{self, Os};

pub fn cmd_init(
    dir: Option<&Path>,
    url: Option<&str>,
    flag_profiles: &[String],
    no_install: bool,
    yes: bool,
    on_conflict: OnConflict,
) -> Result<()> {
    let home = util::home()?;
    let cfg_path = config::path(&home);
    if cfg_path.exists() {
        bail!(
            "this machine is already set up ({}); change it with `dots config`",
            cfg_path.display()
        );
    }
    let repo = repo_dir(dir, None, &home)?;
    let existed = repo.exists();

    if let Some(url) = url {
        if repo.exists() && fs::read_dir(&repo)?.next().is_some() {
            bail!("{} already exists and is not empty", repo.display());
        }
        let p = ui::progress(&format!("Cloning {}", short_url(url)));
        git::clone(url, &repo)?;
        drop(p);
        println!(
            "{}",
            ui::done(&format!(
                "Cloned {} to {}",
                short_url(url),
                ui::tilde(&repo, &home)
            ))
        );
    } else if !repo.exists() {
        let base = configs_dir(&repo, "base");
        fs::create_dir_all(&base)?;
        Git::new(&repo).init()?;
        fs::write(base.join(".gitkeep"), "")?;
        fs::write(repo.join(MANIFEST), manifest::greenfield_manifest())?;
        fs::write(repo.join("README.md"), manifest::starter_readme())?;
        println!(
            "{}",
            ui::done(&format!(
                "Created {} (git, {CONFIGS_DIR}/base, {MANIFEST}, README.md)",
                ui::tilde(&repo, &home)
            ))
        );
    } else if !repo.is_dir() {
        bail!("{} exists and is not a directory", repo.display());
    }

    if !repo.join(MANIFEST).exists() {
        let found = manifest::find_configs(&repo);
        let (names, under_configs) = (found.names, found.under_configs);
        let skipped = (!found.skipped.is_empty()).then(|| {
            let verb = if found.skipped.len() == 1 {
                "has"
            } else {
                "have"
            };
            format!(
                "{} {verb} no dotfiles inside, like .config or .zshrc",
                found.skipped.join(", ")
            )
        });
        if names.is_empty() {
            let why = skipped.map(|s| format!(": {s}")).unwrap_or_default();
            if let Some(url) = url {
                // Cloned by this run into an absent or empty dir: undo it,
                // keeping a folder that was there (and its permissions).
                if existed {
                    for entry in fs::read_dir(&repo)? {
                        let path = entry?.path();
                        if path.is_dir() && !path.is_symlink() {
                            fs::remove_dir_all(&path)?;
                        } else {
                            fs::remove_file(&path)?;
                        }
                    }
                } else {
                    fs::remove_dir_all(&repo)?;
                }
                bail!(
                    "{url} doesn't look like a dotfiles repo{why}. Removed the clone again; check the URL"
                );
            }
            bail!(
                "no config folders in {0}{why}. dots links folders in {CONFIGS_DIR}/ that mirror $HOME, e.g. {CONFIGS_DIR}/base/.config/fish/config.fish → ~/.config/fish/config.fish. Move your files into one (e.g. `mkdir -p {0}/{CONFIGS_DIR}/base && git -C {0} mv .zshrc .config {CONFIGS_DIR}/base/`), then run `dots init` again",
                repo.display()
            );
        }
        if let Some(s) = skipped {
            eprintln!(
                "{}",
                ui::warn(&format!("left in place, not config folders: {s}"))
            );
        }
        let src = manifest::infer_manifest(&names)?;
        if !under_configs {
            move_into_configs(&repo, &names)?;
        }
        util::write_atomic(&repo.join(MANIFEST), src.as_bytes())?;
        println!(
            "{}",
            ui::done(&format!(
                "Wrote {MANIFEST} with one profile per config folder: {}",
                names.join(", ")
            ))
        );
        println!("\nReview it (and `git status`), then run `dots init` again.");
        return Ok(());
    }

    let m = load_manifest(&repo, None)?;
    let interactive = ui::stdin_is_tty() && !yes;
    let mut profiles = if flag_profiles.is_empty() {
        m.suggest(Os::current(), &util::has_cmd)
    } else {
        flag_profiles.to_vec()
    };
    if interactive && flag_profiles.is_empty() {
        let q = if profiles.is_empty() {
            "Profiles for this machine ›".to_string()
        } else {
            format!("Profiles: {} · add more? ›", profiles.join(", "))
        };
        let answer = with_terminal(|io| {
            writeln!(
                io.err,
                "  {}",
                ui::dim(&format!("available: {}", m.profile_names()))
            )?;
            io.ask(&q)
        })?
        .unwrap_or_default();
        if !answer.is_empty() {
            profiles = merge_profiles(profiles, csv(&answer));
            println!(
                "{}",
                ui::done(&format!("Profiles: {}", profiles.join(", ")))
            );
        }
    }
    if profiles.is_empty() {
        bail!(
            "no profiles selected; pass --profile <name> (available: {})",
            m.profile_names()
        );
    }
    let sel = m.select(&profiles)?;
    let installs = if no_install {
        false
    } else if interactive {
        with_terminal(|io| io.confirm("Install packages and run setup scripts?", true))?
    } else {
        true
    };

    let app = App {
        home: home.clone(),
        cfg: Config {
            repo: repo.clone(),
            profiles,
            installs,
        },
        repo,
    };
    app.cfg.write(&home)?;

    let res = app
        .link(
            &m,
            &sel,
            LinkOpts {
                dry: false,
                on_conflict,
            },
        )
        .context("linking failed; the machine config is saved, finish with `dots link` then `dots install`")?;
    print_link(&res);
    if installs {
        app.install(&m, &sel, false)?;
    }
    println!(
        "\n{}",
        ui::dim(
            "Next: `dots` to sync · `dots status` for an overview · `dots config` to change profiles"
        )
    );
    Ok(())
}

/// Stow-style repo: move top-level config folders into `configs/` (git-aware).
fn move_into_configs(repo: &Path, names: &[String]) -> Result<()> {
    fs::create_dir_all(repo.join(CONFIGS_DIR))?;
    let git = Some(Git::new(repo)).filter(Git::is_repo);
    for n in names {
        let to = format!("{CONFIGS_DIR}/{n}");
        let moved = git.as_ref().is_some_and(|g| g.mv(n, &to).is_ok());
        if !moved {
            fs::rename(repo.join(n), repo.join(&to))
                .with_context(|| format!("moving {n}/ to {to}/"))?;
        }
    }
    println!(
        "{}",
        ui::done(&format!("Moved {} into {CONFIGS_DIR}/", names.join(", ")))
    );
    Ok(())
}

fn csv(s: &str) -> Vec<String> {
    s.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// `base` plus `extra`, without duplicates, in order.
fn merge_profiles(mut base: Vec<String>, extra: Vec<String>) -> Vec<String> {
    for p in extra {
        if !base.contains(&p) {
            base.push(p);
        }
    }
    base
}

/// `emsrdl/dotfiles` for `git@github.com:emsrdl/dotfiles.git` and https URLs;
/// local paths stay paths.
fn short_url(url: &str) -> String {
    if url.starts_with(['/', '.', '~']) {
        return url.to_string();
    }
    let u = url.trim_end_matches('/').trim_end_matches(".git");
    let parts: Vec<&str> = u.rsplit(['/', ':']).take(2).collect();
    match parts.as_slice() {
        [repo, owner] if !owner.is_empty() => format!("{owner}/{repo}"),
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{csv, merge_profiles, short_url};

    #[test]
    fn typed_profiles_extend_suggestions() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            merge_profiles(v(&["base", "mac"]), csv("extended, mac base")),
            v(&["base", "mac", "extended"])
        );
        assert_eq!(merge_profiles(v(&[]), csv("base")), v(&["base"]));
    }

    #[test]
    fn short_url_forms() {
        assert_eq!(
            short_url("git@github.com:emsrdl/dotfiles.git"),
            "emsrdl/dotfiles"
        );
        assert_eq!(
            short_url("https://github.com/emsrdl/dotfiles"),
            "emsrdl/dotfiles"
        );
        assert_eq!(short_url("/srv/git/dots.git"), "/srv/git/dots.git");
    }
}
