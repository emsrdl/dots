//! `dots.toml`: profiles select modules (config folders) and installs (packages only).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use toml::Value;

use crate::util::Os;

pub const MANIFEST: &str = "dots.toml";
pub const GUIDE: &str = "DOTS.md";
pub const GUIDE_TEXT: &str = include_str!("assets/DOTS.md");
pub const SETUP_DIR: &str = "setup";
const BUILTIN_IGNORE: &[&str] = &[".git", ".gitkeep", ".DS_Store"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Always,
    If { os: Vec<Os>, has_cmd: Vec<String> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub when: Option<When>,
    pub modules: Vec<String>,
    pub installs: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Packages {
    #[serde(default)]
    pub brew: Vec<String>,
    #[serde(default)]
    pub pacman: Vec<String>,
    #[serde(default)]
    pub apt: Vec<String>,
    #[serde(default)]
    pub mise: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub ignore: Vec<String>,
    pub profiles: BTreeMap<String, Profile>,
    pub modules: BTreeMap<String, Packages>,
    pub installs: BTreeMap<String, Packages>,
}

/// What a machine's profiles resolve to, in profile order, deduplicated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub modules: Vec<String>,
    pub installs: Vec<String>,
}

impl Selection {
    /// Modules then installs: the order packages and setup scripts run in.
    pub fn units(&self) -> impl Iterator<Item = &str> {
        self.modules
            .iter()
            .chain(&self.installs)
            .map(String::as_str)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    profiles: BTreeMap<String, RawProfile>,
    #[serde(default)]
    modules: BTreeMap<String, Packages>,
    #[serde(default)]
    installs: BTreeMap<String, Packages>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    when: Option<Value>,
    #[serde(default)]
    modules: Vec<String>,
    #[serde(default)]
    installs: Vec<String>,
}

pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn strings(v: &Value, what: &str) -> Result<Vec<String>> {
    match v {
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .with_context(|| format!("`{what}` must contain strings"))
            })
            .collect(),
        _ => bail!("`{what}` must be a string or a list of strings"),
    }
}

fn parse_when(v: &Value) -> Result<When> {
    match v {
        Value::String(s) if s == "always" => Ok(When::Always),
        Value::Table(t) => {
            let mut os = Vec::new();
            let mut has_cmd = Vec::new();
            for (k, v) in t {
                match k.as_str() {
                    "os" => {
                        for o in strings(v, "os")? {
                            os.push(Os::parse(&o).with_context(|| {
                                format!("unknown os `{o}` (use macos, linux, windows)")
                            })?);
                        }
                    }
                    "has_cmd" => has_cmd = strings(v, "has_cmd")?,
                    _ => bail!("unknown key `when.{k}` (use os, has_cmd)"),
                }
            }
            Ok(When::If { os, has_cmd })
        }
        _ => bail!("`when` must be \"always\" or a table like {{ os = \"macos\" }}"),
    }
}

impl When {
    pub fn matches(&self, os: Os, has_cmd: &dyn Fn(&str) -> bool) -> bool {
        match self {
            When::Always => true,
            When::If {
                os: oss,
                has_cmd: cmds,
            } => (oss.is_empty() || oss.contains(&os)) && cmds.iter().all(|c| has_cmd(c)),
        }
    }
}

impl Manifest {
    /// Schema-level parse + validation (no filesystem access).
    pub fn parse(src: &str) -> Result<Manifest> {
        let raw: Raw = toml::from_str(src)?;
        let mut profiles = BTreeMap::new();
        for (name, p) in raw.profiles {
            let when = p
                .when
                .as_ref()
                .map(parse_when)
                .transpose()
                .with_context(|| format!("profile `{name}`"))?;
            profiles.insert(
                name,
                Profile {
                    when,
                    modules: p.modules,
                    installs: p.installs,
                },
            );
        }
        let m = Manifest {
            ignore: raw.ignore,
            profiles,
            modules: raw.modules,
            installs: raw.installs,
        };
        m.validate()?;
        Ok(m)
    }

    /// Parse and validate against the repo's folders (V14).
    pub fn load(repo: &Path) -> Result<Manifest> {
        let p = repo.join(MANIFEST);
        let src =
            std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let m = Manifest::parse(&src).with_context(|| format!("invalid {}", p.display()))?;
        m.validate_repo(repo)
            .with_context(|| format!("invalid {}", p.display()))?;
        Ok(m)
    }

    fn validate(&self) -> Result<()> {
        let names = self
            .profiles
            .keys()
            .chain(self.modules.keys())
            .chain(self.installs.keys());
        for n in names {
            if !valid_name(n) {
                bail!("invalid name `{n}` (use letters, digits, `-`, `_`)");
            }
        }
        for (name, p) in &self.profiles {
            for m in &p.modules {
                if !valid_name(m) || m == SETUP_DIR {
                    bail!("profile `{name}`: invalid module name `{m}`");
                }
                if self.installs.contains_key(m) {
                    bail!("profile `{name}`: `{m}` is an install; list it under `installs`");
                }
            }
            for i in &p.installs {
                if !self.installs.contains_key(i) {
                    bail!("profile `{name}`: install `{i}` has no [installs.{i}] section");
                }
            }
        }
        for n in self.modules.keys() {
            if n == SETUP_DIR {
                bail!("`{SETUP_DIR}` is reserved for setup scripts");
            }
            if self.installs.contains_key(n) {
                bail!("`{n}` is declared as both a module and an install");
            }
        }
        for (n, pk) in self.modules.iter().chain(&self.installs) {
            if pk.brew.iter().any(|b| b.strip_prefix("cask:") == Some("")) {
                bail!("`{n}`: empty `cask:` entry");
            }
        }
        self.ignore_set()?;
        Ok(())
    }

    /// A missing module folder is only a link-time warning: git does not track
    /// empty dirs, so a fresh clone may lack one (§B.3).
    fn validate_repo(&self, repo: &Path) -> Result<()> {
        for i in self.installs.keys() {
            if repo.join(i).exists() {
                bail!("install `{i}` must not have a folder; use [modules.{i}] for config folders");
            }
        }
        Ok(())
    }

    /// Every module referenced by a profile or declared with packages.
    pub fn all_modules(&self) -> BTreeSet<&str> {
        self.profiles
            .values()
            .flat_map(|p| p.modules.iter())
            .chain(self.modules.keys())
            .map(String::as_str)
            .collect()
    }

    pub fn profile_names(&self) -> String {
        let v: Vec<&str> = self.profiles.keys().map(String::as_str).collect();
        if v.is_empty() {
            "(none)".into()
        } else {
            v.join(", ")
        }
    }

    pub fn select(&self, profiles: &[String]) -> Result<Selection> {
        let mut s = Selection::default();
        for name in profiles {
            let p = self.profiles.get(name).with_context(|| {
                format!(
                    "unknown profile `{name}`; available: {}",
                    self.profile_names()
                )
            })?;
            for m in &p.modules {
                if !s.modules.contains(m) {
                    s.modules.push(m.clone());
                }
            }
            for i in &p.installs {
                if !s.installs.contains(i) {
                    s.installs.push(i.clone());
                }
            }
        }
        Ok(s)
    }

    /// Profiles whose `when` matches this machine (used by `dots init` only, V15).
    pub fn suggest(&self, os: Os, has_cmd: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|(_, p)| p.when.as_ref().is_some_and(|w| w.matches(os, has_cmd)))
            .map(|(n, _)| n.clone())
            .collect()
    }

    pub fn packages(&self, unit: &str) -> Option<&Packages> {
        self.modules.get(unit).or_else(|| self.installs.get(unit))
    }

    pub fn is_unit(&self, name: &str) -> bool {
        self.all_modules().contains(name) || self.installs.contains_key(name)
    }

    fn ignore_set(&self) -> Result<Ignore> {
        let pats: Vec<String> = BUILTIN_IGNORE
            .iter()
            .map(|s| s.to_string())
            .chain(self.ignore.iter().cloned())
            .collect();
        Ignore::new(&pats)
    }

    pub fn ignore(&self) -> Ignore {
        self.ignore_set().expect("validated in parse")
    }
}

/// `dots.toml` text with `module` appended to `profile`'s modules, or to a new
/// profile named after the module. Comments and layout are kept.
pub fn add_module_to(src: &str, module: &str, profile: Option<&str>) -> Result<String> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};
    let m = Manifest::parse(src)?;
    if !valid_name(module) || module == SETUP_DIR {
        bail!("invalid module name `{module}` (use letters, digits, `-`, `_`; not `{SETUP_DIR}`)");
    }
    if m.installs.contains_key(module) {
        bail!("`{module}` is already an install");
    }
    let mut doc: DocumentMut = src.parse()?;
    let profiles = doc
        .entry("profiles")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_like_mut()
        .context("`profiles` must be a table")?;
    match profile {
        Some(p) => {
            let t = profiles
                .get_mut(p)
                .and_then(Item::as_table_like_mut)
                .with_context(|| {
                    format!("unknown profile `{p}`; available: {}", m.profile_names())
                })?;
            if t.get("modules").is_none() {
                t.insert("modules", value(Array::new()));
            }
            let arr = t
                .get_mut("modules")
                .and_then(Item::as_array_mut)
                .context("`modules` must be a list")?;
            if arr.iter().any(|v| v.as_str() == Some(module)) {
                bail!("profile `{p}` already has module `{module}`");
            }
            arr.push(module);
        }
        None => {
            if profiles.contains_key(module) {
                bail!("profile `{module}` already exists; use --profile {module}");
            }
            let mut t = Table::new();
            t.insert("modules", value(Array::from_iter([module])));
            profiles.insert(module, Item::Table(t));
        }
    }
    let out = doc.to_string();
    Manifest::parse(&out).context("edited dots.toml would be invalid")?;
    Ok(out)
}

// ---------------------------------------------------------------- ignore (V8)

/// A relative path is ignored if a glob matches the whole path or any single
/// component. `*` never crosses `/`.
pub struct Ignore {
    set: GlobSet,
}

impl Ignore {
    pub fn new(patterns: &[String]) -> Result<Ignore> {
        let mut b = GlobSetBuilder::new();
        for pat in patterns {
            let g = GlobBuilder::new(pat.trim_end_matches('/'))
                .literal_separator(true)
                .build()
                .with_context(|| format!("invalid ignore glob `{pat}`"))?;
            b.add(g);
        }
        Ok(Ignore { set: b.build()? })
    }

    pub fn is_ignored(&self, rel: &Path) -> bool {
        self.set.is_match(rel) || rel.components().any(|c| self.set.is_match(c.as_os_str()))
    }
}

// ---------------------------------------------------------------- templates

pub fn greenfield_manifest() -> String {
    "[profiles.base]\nwhen = \"always\"\nmodules = [\"base\"]\n".to_string()
}

/// Top-level dirs that hold repo tooling, not `$HOME` mirrors.
const NON_MODULE_DIRS: &[&str] = &["scripts", "assets", "docs", SETUP_DIR];

fn infer_when(name: &str) -> Option<String> {
    if matches!(name, "base" | "common" | "shared" | "core") {
        return Some("\"always\"".into());
    }
    let (head, tail) = name.split_once('-').unwrap_or((name, ""));
    let os = Os::parse(head)?;
    let cmd = match tail {
        "arch" => Some("pacman"),
        "debian" | "ubuntu" => Some("apt-get"),
        _ => None,
    };
    Some(match cmd {
        Some(c) => format!("{{ os = \"{}\", has_cmd = \"{c}\" }}", os.name()),
        None => format!("{{ os = \"{}\" }}", os.name()),
    })
}

/// `dots.toml` for an existing repo: one profile per top-level folder.
pub fn infer_manifest(repo: &Path) -> Result<(String, Vec<String>)> {
    let mut names: Vec<String> = std::fs::read_dir(repo)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && !NON_MODULE_DIRS.contains(&n.as_str()) && valid_name(n))
        .collect();
    names.sort();
    let mut out = String::new();
    for n in &names {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("[profiles.{n}]\n"));
        if let Some(w) = infer_when(n) {
            out.push_str(&format!("when = {w}\n"));
        }
        out.push_str(&format!("modules = [\"{n}\"]\n"));
    }
    Manifest::parse(&out).context("inferred manifest is invalid")?;
    Ok((out, names))
}

pub fn starter_readme() -> String {
    "# dotfiles\n\n\
     Managed with [dots](https://github.com/emsrdl/dots); see [DOTS.md](DOTS.md).\n\n\
     ```bash\n\
     dots init <this-repo-url>   # new machine\n\
     dots                        # daily: pull, link, commit, push\n\
     ```\n"
        .to_string()
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = r#"
ignore = [".backup"]

[profiles.base]
when = "always"
modules = ["base"]

[profiles.mac]
when = { os = "macos" }
modules = ["mac"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
modules = ["linux", "linux-arch"]

[profiles.full]
modules = ["extended"]

[profiles.desktop]
installs = ["hyprland"]

[modules.mac]
brew = ["git", "cask:ghostty"]

[modules.linux-arch]
pacman = ["git"]
mise = ["carapace"]

[installs.hyprland]
pacman = ["ghostty"]
"#;

    fn names(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }

    #[test]
    fn parses_real_shape() {
        let m = Manifest::parse(REAL).unwrap();
        assert_eq!(m.profiles.len(), 5);
        assert_eq!(m.profiles["base"].when, Some(When::Always));
        assert_eq!(m.profiles["full"].when, None);
        assert_eq!(m.modules["mac"].brew, vec!["git", "cask:ghostty"]);
        assert_eq!(m.installs["hyprland"].pacman, vec!["ghostty"]);
        assert_eq!(
            m.all_modules().into_iter().collect::<Vec<_>>(),
            vec!["base", "extended", "linux", "linux-arch", "mac"]
        );
    }

    #[test]
    fn select_keeps_profile_order_and_dedups() {
        let m = Manifest::parse(REAL).unwrap();
        let p: Vec<String> = ["arch", "base", "full", "desktop", "base"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let s = m.select(&p).unwrap();
        assert_eq!(
            names(&s.modules),
            vec!["linux", "linux-arch", "base", "extended"]
        );
        assert_eq!(names(&s.installs), vec!["hyprland"]);
        let e = m.select(&["ful".into()]).unwrap_err().to_string();
        assert!(
            e.contains("unknown profile `ful`") && e.contains("full"),
            "{e}"
        );
    }

    #[test]
    fn v15_suggest_uses_when() {
        let m = Manifest::parse(REAL).unwrap();
        let pacman = |c: &str| c == "pacman";
        assert_eq!(m.suggest(Os::Mac, &pacman), vec!["base", "mac"]);
        assert_eq!(m.suggest(Os::Linux, &pacman), vec!["arch", "base"]);
        assert_eq!(m.suggest(Os::Linux, &|_| false), vec!["base"]);
    }

    #[test]
    fn v14_rejects_bad_manifests() {
        for bad in [
            "[profiles.x]\nwhen = { os = \"macso\" }",
            "[profiles.x]\nwhen = \"sometimes\"",
            "[profiles.x]\nwhen = { profile = \"full\" }",
            "[profiles.x]\nmodulez = [\"a\"]",
            "[profiles.x]\ninstalls = [\"nope\"]",
            "[profiles.x]\nmodules = [\"setup\"]",
            "[profiles.x]\nmodules = [\"../up\"]",
            "[profiles.x]\nmodules = [\"h\"]\n[installs.h]",
            "[modules.a]\n[installs.a]",
            "[modules.a]\ncask = [\"x\"]",
            "[modules.a]\nbrew = [\"cask:\"]",
            "ignore = [\"[\"]",
        ] {
            assert!(Manifest::parse(bad).is_err(), "accepted: {bad}");
        }
    }

    #[test]
    fn v14_validates_against_repo_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::write(
            r.join(MANIFEST),
            "[profiles.p]\nmodules = [\"a\"]\ninstalls = [\"i\"]\n[installs.i]\n",
        )
        .unwrap();
        Manifest::load(r).unwrap();
        std::fs::create_dir(r.join("i")).unwrap();
        let e = format!("{:#}", Manifest::load(r).unwrap_err());
        assert!(e.contains("must not have a folder"), "{e}");
    }

    #[test]
    fn v8_ignore_matches_full_path_or_component() {
        let m =
            Manifest::parse("ignore = [\"*.swp\", \"nvim/lazy-lock.json\", \"cache/\"]").unwrap();
        let ig = m.ignore();
        assert!(ig.is_ignored(Path::new(".git")));
        assert!(ig.is_ignored(Path::new(".config/foo/.git/HEAD")));
        assert!(ig.is_ignored(Path::new(".config/x/.DS_Store")));
        assert!(ig.is_ignored(Path::new(".config/a/b.swp")));
        assert!(ig.is_ignored(Path::new("nvim/lazy-lock.json")));
        assert!(ig.is_ignored(Path::new(".cache/x/cache")));
        assert!(!ig.is_ignored(Path::new(".config/nvim/lazy-lock.json")));
        assert!(!ig.is_ignored(Path::new(".config/fish/config.fish")));
    }

    #[test]
    fn add_module_keeps_comments_and_validates() {
        let src = "# my dotfiles\n[profiles.mac]\nwhen = { os = \"macos\" }\nmodules = [\"mac\"] # mine\n\n[modules.mac]\nbrew = [\"git\"]\n\n[installs.tools]\n";
        let out = add_module_to(src, "work", Some("mac")).unwrap();
        assert!(out.starts_with("# my dotfiles\n"), "{out}");
        assert!(
            out.contains("modules = [\"mac\", \"work\"] # mine"),
            "{out}"
        );
        let m = Manifest::parse(&out).unwrap();
        assert_eq!(m.profiles["mac"].modules, vec!["mac", "work"]);

        let out = add_module_to(src, "work", None).unwrap();
        let m = Manifest::parse(&out).unwrap();
        assert_eq!(m.profiles["work"].modules, vec!["work"]);
        assert_eq!(m.profiles["work"].when, None);
        assert!(out.contains("[profiles.work]"), "{out}");

        let out = add_module_to("[profiles.p]\nwhen = \"always\"\n", "x", Some("p")).unwrap();
        assert_eq!(
            Manifest::parse(&out).unwrap().profiles["p"].modules,
            vec!["x"]
        );
        let out = add_module_to("", "x", None).unwrap();
        assert_eq!(
            Manifest::parse(&out).unwrap().profiles["x"].modules,
            vec!["x"]
        );

        for (name, prof, needle) in [
            ("mac", Some("mac"), "already has module"),
            ("work", Some("nope"), "unknown profile `nope`"),
            ("mac", None, "profile `mac` already exists"),
            ("tools", None, "already an install"),
            ("setup", None, "invalid module name"),
            ("a b", None, "invalid module name"),
        ] {
            let e = add_module_to(src, name, prof).unwrap_err().to_string();
            assert!(e.contains(needle), "{name}: {e}");
        }
    }

    #[test]
    fn templates_are_valid() {
        let g = Manifest::parse(&greenfield_manifest()).unwrap();
        assert_eq!(g.profiles["base"].modules, vec!["base"]);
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
            "extended",
            "scripts",
            "setup",
            ".git",
        ] {
            std::fs::create_dir(tmp.path().join(d)).unwrap();
        }
        let (src, n) = infer_manifest(tmp.path()).unwrap();
        assert_eq!(
            n,
            vec!["base", "extended", "linux-arch", "linux-debian", "mac"]
        );
        let m = Manifest::parse(&src).unwrap();
        assert_eq!(m.profiles["base"].when, Some(When::Always));
        assert_eq!(m.profiles["extended"].when, None);
        assert_eq!(
            m.profiles["linux-arch"].when,
            Some(When::If {
                os: vec![Os::Linux],
                has_cmd: vec!["pacman".into()]
            })
        );
        assert_eq!(m.profiles["mac"].modules, vec!["mac"]);
    }
}
