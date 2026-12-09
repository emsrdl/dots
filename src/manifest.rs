//! `dots.toml` schema (I.manifest), `when` matching, ignore globs (V8), init templates.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;

use crate::util::Os;

pub const MANIFEST: &str = "dots.toml";

/// `str | [str]` in TOML.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    #[default]
    None,
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn items(&self) -> Vec<&str> {
        match self {
            OneOrMany::One(s) => vec![s.as_str()],
            OneOrMany::Many(v) => v.iter().map(String::as_str).collect(),
            OneOrMany::None => vec![],
        }
    }
    fn is_empty(&self) -> bool {
        self.items().is_empty()
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct When {
    #[serde(default)]
    pub os: OneOrMany,
    #[serde(default)]
    pub has_cmd: OneOrMany,
    #[serde(default)]
    pub profile: OneOrMany,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Install {
    #[serde(default)]
    pub brew: Vec<String>,
    #[serde(default)]
    pub cask: Vec<String>,
    #[serde(default)]
    pub pacman: Vec<String>,
    #[serde(default)]
    pub apt: Vec<String>,
    #[serde(default)]
    pub run: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub path: Option<String>,
    #[serde(default)]
    pub when: When,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default)]
    pub install: Install,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub ignore: Vec<String>,
    /// BTreeMap: deterministic (alphabetical) module order everywhere.
    #[serde(default)]
    pub modules: BTreeMap<String, Module>,
}

/// Machine facts that `when` is evaluated against.
pub struct Ctx<'a> {
    pub os: Os,
    pub profiles: &'a [String],
    pub has_cmd: &'a dyn Fn(&str) -> bool,
}

impl When {
    /// All present conditions must hold (AND); within `os`/`profile` any entry
    /// may match (OR); `has_cmd` requires every listed command.
    pub fn matches(&self, ctx: &Ctx) -> bool {
        let os_ok =
            self.os.is_empty() || self.os.items().iter().any(|o| Os::parse(o) == Some(ctx.os));
        let cmd_ok = self.has_cmd.items().iter().all(|c| (ctx.has_cmd)(c));
        let prof_ok = self.profile.is_empty()
            || self
                .profile
                .items()
                .iter()
                .any(|p| ctx.profiles.iter().any(|a| a == p));
        os_ok && cmd_ok && prof_ok
    }
}

impl Module {
    pub fn dir(&self, name: &str) -> String {
        self.path.clone().unwrap_or_else(|| name.to_string())
    }
}

impl Manifest {
    pub fn parse(src: &str) -> Result<Manifest> {
        let m: Manifest = toml::from_str(src)?;
        m.validate()?;
        Ok(m)
    }

    pub fn load(repo: &Path) -> Result<Manifest> {
        let p = repo.join(MANIFEST);
        let src =
            std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        Manifest::parse(&src).with_context(|| format!("parsing {}", p.display()))
    }

    fn validate(&self) -> Result<()> {
        for (name, m) in &self.modules {
            for o in m.when.os.items() {
                if Os::parse(o).is_none() {
                    bail!("module `{name}`: unknown os `{o}` (use macos, linux, windows)");
                }
            }
            let dir = m.dir(name);
            let p = Path::new(&dir);
            if p.is_absolute() || p.components().any(|c| c.as_os_str() == "..") {
                bail!("module `{name}`: path `{dir}` must be relative inside the repo");
            }
            Ignore::new(&self.ignore, &m.ignore).with_context(|| format!("module `{name}`"))?;
        }
        Ignore::new(&self.ignore, &[])?;
        Ok(())
    }

    /// `(name, module)` pairs whose `when` matches, in manifest (alphabetical) order.
    pub fn active<'a>(&'a self, ctx: &Ctx) -> Vec<(&'a str, &'a Module)> {
        self.modules
            .iter()
            .filter(|(_, m)| m.when.matches(ctx))
            .map(|(n, m)| (n.as_str(), m))
            .collect()
    }
}

// ---------------------------------------------------------------- ignore (V8)

/// Global + module globs. A relative path is ignored if the glob matches the
/// whole path or any single component. `*` never crosses `/`.
pub struct Ignore {
    set: GlobSet,
}

impl Ignore {
    pub fn new(global: &[String], module: &[String]) -> Result<Ignore> {
        let mut b = GlobSetBuilder::new();
        for pat in global.iter().chain(module) {
            let g: Glob = GlobBuilder::new(pat.trim_end_matches('/'))
                .literal_separator(true)
                .build()
                .with_context(|| format!("invalid ignore glob `{pat}`"))?;
            b.add(g);
        }
        Ok(Ignore { set: b.build()? })
    }

    /// `rel` is relative to the module root. Callers check directories before
    /// descending so ignored subtrees are never walked.
    pub fn is_ignored(&self, rel: &Path) -> bool {
        self.set.is_match(rel) || rel.components().any(|c| self.set.is_match(c.as_os_str()))
    }
}

// ---------------------------------------------------------------- templates

pub const DEFAULT_IGNORE: &[&str] = &[".git", ".DS_Store", "*.swp", "__pycache__"];

fn ignore_line() -> String {
    let items: Vec<String> = DEFAULT_IGNORE.iter().map(|s| format!("{s:?}")).collect();
    format!("ignore = [{}]\n", items.join(", "))
}

/// Greenfield `dots.toml`: a single always-on `base` module.
pub fn greenfield_manifest() -> String {
    format!(
        "# dots manifest — https://github.com/emsrdl/dots\n{}\n\
         [modules.base]\n\
         # when = {{ os = \"macos\", has_cmd = \"git\", profile = \"full\" }}\n\
         # ignore = [\"README.md\"]\n\n\
         # [modules.base.install]\n\
         # brew = [\"git\"]\n\
         # cask = []\n\
         # pacman = [\"git\"]\n\
         # apt = [\"git\"]\n\
         # run = [\"bash scripts/setup.sh\"]\n",
        ignore_line()
    )
}

/// Top-level dirs that hold repo tooling, not `$HOME` mirrors.
const NON_MODULE_DIRS: &[&str] = &["scripts", "assets", "docs", "setup"];

/// Infer `when` from a directory name: `mac`, `linux`, `linux-arch`, …
fn infer_when(name: &str) -> Option<String> {
    let (head, tail) = name.split_once('-').unwrap_or((name, ""));
    let os = Os::parse(head)?;
    let cmd = match tail {
        "arch" => Some("pacman"),
        "debian" | "ubuntu" => Some("apt-get"),
        "brew" => Some("brew"),
        _ => None,
    };
    Some(match cmd {
        Some(c) => format!("when = {{ os = \"{}\", has_cmd = \"{c}\" }}", os.name()),
        None => format!("when = {{ os = \"{}\" }}", os.name()),
    })
}

/// `dots.toml` for an existing repo dir: one module per visible top-level dir.
pub fn infer_manifest(repo: &Path) -> Result<(String, Vec<String>)> {
    let mut names: Vec<String> = std::fs::read_dir(repo)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && !NON_MODULE_DIRS.contains(&n.as_str()))
        .collect();
    names.sort();
    let mut out = format!(
        "# dots manifest — https://github.com/emsrdl/dots\n{}",
        ignore_line()
    );
    for n in &names {
        let key = if n
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            n.clone()
        } else {
            format!("{n:?}")
        };
        out.push_str(&format!("\n[modules.{key}]\n"));
        if let Some(w) = infer_when(n) {
            out.push_str(&w);
            out.push('\n');
        }
    }
    Manifest::parse(&out).context("inferred manifest is invalid")?;
    Ok((out, names))
}

pub fn starter_readme() -> String {
    "# dotfiles\n\n\
     Managed with [dots](https://github.com/emsrdl/dots).\n\n\
     Each top-level folder is a module that mirrors `$HOME` (e.g. `base/.config/fish/config.fish`\n\
     → `~/.config/fish/config.fish`). Modules and their conditions live in `dots.toml`.\n\n\
     ```bash\n\
     dots init <this-repo-url>   # on a new machine\n\
     dots                        # daily: pull, link, commit, push\n\
     dots add ~/.gitconfig -m base\n\
     ```\n"
        .to_string()
}

pub fn module_root(repo: &Path, name: &str, m: &Module) -> PathBuf {
    repo.join(m.dir(name))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(os: Os, profiles: &'a [String], cmds: &'a dyn Fn(&str) -> bool) -> Ctx<'a> {
        Ctx {
            os,
            profiles,
            has_cmd: cmds,
        }
    }

    const REAL: &str = r#"
ignore = [".git", ".DS_Store", "setup", "__pycache__"]
[modules.base]
ignore = [".gitconfig.local"]
[modules.base.install]
brew = ["git"]
apt = ["fish"]
[modules.extended]
when = { profile = "full" }
[modules.mac]
when = { os = "macos" }
[modules.linux-arch]
when = { os = "linux", has_cmd = "pacman" }
[modules.both]
when = { os = ["mac", "linux"], profile = ["work", "full"] }
"#;

    #[test]
    fn parses_real_shape() {
        let m = Manifest::parse(REAL).unwrap();
        assert_eq!(m.modules.len(), 5);
        assert_eq!(m.modules["base"].install.brew, vec!["git"]);
        assert_eq!(m.modules["base"].dir("base"), "base");
    }

    #[test]
    fn when_matching() {
        let m = Manifest::parse(REAL).unwrap();
        let full = vec!["full".to_string()];
        let none: Vec<String> = vec![];
        let yes = |_: &str| true;
        let no = |_: &str| false;

        let names = |c: &Ctx| {
            m.active(c)
                .iter()
                .map(|(n, _)| n.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&ctx(Os::Mac, &full, &no)),
            vec!["base", "both", "extended", "mac"]
        );
        assert_eq!(
            names(&ctx(Os::Linux, &none, &yes)),
            vec!["base", "linux-arch"]
        );
        assert_eq!(
            names(&ctx(Os::Linux, &full, &|c: &str| c == "pacman")),
            vec!["base", "both", "extended", "linux-arch"]
        );
    }

    #[test]
    fn rejects_bad_manifests() {
        assert!(Manifest::parse("[modules.x]\nwhen = { os = \"macso\" }").is_err());
        assert!(Manifest::parse("[modules.x]\npath = \"../escape\"").is_err());
        assert!(Manifest::parse("[modules.x]\nwhenn = {}").is_err());
        assert!(Manifest::parse("ignore = [\"[\"]").is_err());
    }

    #[test]
    fn ignore_matches_full_path_or_component() {
        let ig = Ignore::new(
            &[".git".into(), "*.swp".into(), "nvim/lazy-lock.json".into()],
            &["README.md".into(), "cache/".into()],
        )
        .unwrap();
        assert!(ig.is_ignored(Path::new(".git")));
        assert!(ig.is_ignored(Path::new(".config/foo/.git/HEAD")));
        assert!(ig.is_ignored(Path::new(".config/a/b.swp")));
        assert!(ig.is_ignored(Path::new("nvim/lazy-lock.json")));
        assert!(ig.is_ignored(Path::new("README.md")));
        assert!(ig.is_ignored(Path::new(".cache/x/cache")));
        assert!(!ig.is_ignored(Path::new(".config/nvim/lazy-lock.json")));
        assert!(!ig.is_ignored(Path::new(".config/fish/config.fish")));
    }

    #[test]
    fn templates_are_valid() {
        let g = Manifest::parse(&greenfield_manifest()).unwrap();
        assert!(g.modules.contains_key("base"));
        assert!(starter_readme().contains("dots"));
    }

    #[test]
    fn infer_from_existing_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        for d in [
            "base",
            "mac",
            "linux-arch",
            "linux-debian",
            "scripts",
            ".git",
        ] {
            std::fs::create_dir(tmp.path().join(d)).unwrap();
        }
        std::fs::write(tmp.path().join("setup.sh"), "").unwrap();
        let (src, names) = infer_manifest(tmp.path()).unwrap();
        assert_eq!(names, vec!["base", "linux-arch", "linux-debian", "mac"]);
        let m = Manifest::parse(&src).unwrap();
        assert_eq!(m.modules["mac"].when.os, OneOrMany::One("macos".into()));
        assert_eq!(
            m.modules["linux-arch"].when.has_cmd,
            OneOrMany::One("pacman".into())
        );
        assert_eq!(
            m.modules["linux-debian"].when.has_cmd,
            OneOrMany::One("apt-get".into())
        );
        assert!(m.modules["base"].when.os.is_empty());
    }
}
