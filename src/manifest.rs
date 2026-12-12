//! `dots.toml`: profiles select configs (folders), packages (lists per
//! package manager) and setup scripts. Only profiles combine them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use toml::Value;

use crate::util::Os;

pub const MANIFEST: &str = "dots.toml";
/// Where the `dots.toml` format is documented; named in every manifest error.
pub const DOCS_URL: &str = "https://github.com/emsrdl/dots/blob/main/docs/reference.md#dotstoml";
pub const SETUP_DIR: &str = "setup";
pub const CONFIGS_DIR: &str = "configs";

/// Folder of configs `name`: `<repo>/configs/<name>`.
pub fn configs_dir(repo: &Path, name: &str) -> std::path::PathBuf {
    repo.join(CONFIGS_DIR).join(name)
}

/// Setup script `name`: `<repo>/setup/<name>.sh`.
pub fn setup_path(repo: &Path, name: &str) -> std::path::PathBuf {
    repo.join(SETUP_DIR).join(format!("{name}.sh"))
}

/// Names of the `setup/*.sh` scripts, sorted.
fn setup_scripts(repo: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(repo.join(SETUP_DIR))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".sh").map(str::to_string))
        .collect();
    v.sort();
    v
}
const BUILTIN_IGNORE: &[&str] = &[".git", ".gitkeep", ".DS_Store"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Always,
    If { os: Vec<Os>, has_cmd: Vec<String> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub when: Option<When>,
    pub configs: Vec<String>,
    pub packages: Vec<String>,
    pub setup: Vec<String>,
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
    pub packages: BTreeMap<String, Packages>,
}

/// What a machine's profiles resolve to, in profile order, deduplicated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub configs: Vec<String>,
    pub packages: Vec<String>,
    pub setup: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    profiles: BTreeMap<String, RawProfile>,
    #[serde(default)]
    packages: BTreeMap<String, Packages>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    when: Option<Value>,
    #[serde(default)]
    configs: Vec<String>,
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default)]
    setup: Vec<String>,
}

fn valid_name(s: &str) -> bool {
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
    /// `always`, `macos`, `linux + pacman`.
    pub fn describe(&self) -> String {
        match self {
            When::Always => "always".into(),
            When::If { os, has_cmd } => {
                let mut parts = Vec::new();
                if !os.is_empty() {
                    let names: Vec<&str> = os.iter().map(|o| o.name()).collect();
                    parts.push(names.join("/"));
                }
                parts.extend(has_cmd.iter().cloned());
                parts.join(" + ")
            }
        }
    }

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
        let m = Manifest::parse_for_repair(src)?;
        m.validate_refs()?;
        Ok(m)
    }

    /// Everything but references: a profile may list packages whose table is
    /// still missing. For `dots new`, which creates exactly those.
    pub fn parse_for_repair(src: &str) -> Result<Manifest> {
        let m = Manifest::from_toml(src)?;
        m.validate_shape()?;
        Ok(m)
    }

    fn from_toml(src: &str) -> Result<Manifest> {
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
                    configs: p.configs,
                    packages: p.packages,
                    setup: p.setup,
                },
            );
        }
        let m = Manifest {
            ignore: raw.ignore,
            profiles,
            packages: raw.packages,
        };
        Ok(m)
    }

    /// Read and validate `<repo>/dots.toml` (V14).
    pub fn load(repo: &Path) -> Result<Manifest> {
        let p = repo.join(MANIFEST);
        let src =
            std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let invalid = || format!("invalid {} (format: {DOCS_URL})", p.display());
        Manifest::parse(&src).with_context(invalid)
    }

    /// Profiles list only packages that have a table.
    fn validate_refs(&self) -> Result<()> {
        for (name, p) in &self.profiles {
            for i in &p.packages {
                if !self.packages.contains_key(i) {
                    bail!(
                        "profile `{name}` lists packages `{i}`, but there is no [packages.{i}] (create it with `dots new packages {i}`)"
                    );
                }
            }
        }
        Ok(())
    }

    /// Names, package entries and ignore globs.
    fn validate_shape(&self) -> Result<()> {
        for n in self.profiles.keys().chain(self.packages.keys()) {
            if !valid_name(n) {
                bail!("invalid name `{n}` (use letters, digits, `-`, `_`)");
            }
        }
        for (name, p) in &self.profiles {
            for (kind, list) in [("configs", &p.configs), ("setup script", &p.setup)] {
                if let Some(bad) = list.iter().find(|n| !valid_name(n)) {
                    bail!("profile `{name}`: invalid {kind} name `{bad}`");
                }
            }
        }
        for (n, pk) in &self.packages {
            if pk.brew.iter().any(|b| b.strip_prefix("cask:") == Some("")) {
                bail!("`{n}`: empty `cask:` entry");
            }
        }
        self.ignore_set()?;
        Ok(())
    }

    /// Every setup script some profile lists.
    pub fn all_setup(&self) -> BTreeSet<&str> {
        self.profiles
            .values()
            .flat_map(|p| p.setup.iter())
            .map(String::as_str)
            .collect()
    }

    /// Every configs name some profile lists.
    pub fn all_configs(&self) -> BTreeSet<&str> {
        self.profiles
            .values()
            .flat_map(|p| p.configs.iter())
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
            for (dst, src) in [
                (&mut s.configs, &p.configs),
                (&mut s.packages, &p.packages),
                (&mut s.setup, &p.setup),
            ] {
                for n in src {
                    if !dst.contains(n) {
                        dst.push(n.clone());
                    }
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

    /// Repo warnings (V22): configs, packages and setup scripts no profile
    /// uses, profile configs without a folder. Errors are `load`'s job.
    /// `machine`: this machine's profiles; then only its configs are checked
    /// for a folder (`None`: every profile, for `check` and `init`).
    pub fn lint(&self, repo: &Path, machine: Option<&[String]>) -> Vec<String> {
        let in_profiles = |pick: fn(&Profile) -> &Vec<String>| -> BTreeSet<&str> {
            self.profiles
                .values()
                .flat_map(|p| pick(p).iter())
                .map(String::as_str)
                .collect()
        };
        let (used_configs, used_packages, used_setup) = (
            in_profiles(|p| &p.configs),
            in_profiles(|p| &p.packages),
            in_profiles(|p| &p.setup),
        );
        let folders = subdirs(&repo.join(CONFIGS_DIR));
        let mut w = Vec::new();
        for n in folders
            .iter()
            .filter(|n| !used_configs.contains(n.as_str()))
        {
            w.push(format!(
                "{CONFIGS_DIR}/{n}/ is in no profile, so it is never linked (add it to a profile's `configs` in {MANIFEST})"
            ));
        }
        for n in self
            .packages
            .keys()
            .filter(|n| !used_packages.contains(n.as_str()))
        {
            w.push(format!(
                "[packages.{n}] is in no profile, so it is never installed (add it to a profile's `packages` in {MANIFEST})"
            ));
        }
        let mine = machine.and_then(|p| self.select(p).ok());
        let wanted = used_configs.iter().filter(|n| {
            mine.as_ref()
                .is_none_or(|s| s.configs.iter().any(|m| m == *n))
        });
        for n in wanted {
            if !configs_dir(repo, n).is_dir() {
                w.push(format!(
                    "configs `{n}` has no folder: create `{CONFIGS_DIR}/{n}/` or run `dots new configs {n}`"
                ));
            }
        }
        let wanted = used_setup.iter().filter(|n| {
            mine.as_ref()
                .is_none_or(|s| s.setup.iter().any(|m| m == *n))
        });
        for n in wanted {
            if !setup_path(repo, n).is_file() {
                w.push(format!(
                    "setup script `{n}` has no file: create `{SETUP_DIR}/{n}.sh` or run `dots new setup {n}`"
                ));
            }
        }
        for n in setup_scripts(repo) {
            if !valid_name(&n) {
                w.push(format!(
                    "{SETUP_DIR}/{n}.sh can't be listed in a profile: rename it (letters, digits, `-`, `_`)"
                ));
            } else if !used_setup.contains(n.as_str()) {
                w.push(format!(
                    "{SETUP_DIR}/{n}.sh is in no profile, so it never runs (add it to a profile's `setup` in {MANIFEST})"
                ));
            }
        }
        w
    }

    fn ignore_set(&self) -> Result<Ignore> {
        Ignore::new(
            BUILTIN_IGNORE
                .iter()
                .copied()
                .chain(self.ignore.iter().map(String::as_str)),
        )
    }

    pub fn ignore(&self) -> Ignore {
        self.ignore_set().expect("validated in parse")
    }
}

/// What a profile lists; also the noun of `dots new <kind>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Configs,
    Packages,
    Setup,
}

impl Kind {
    /// The profile key in `dots.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Configs => "configs",
            Kind::Packages => "packages",
            Kind::Setup => "setup",
        }
    }

    /// Names `p` lists under this key.
    pub fn listed(self, p: &Profile) -> &[String] {
        match self {
            Kind::Configs => &p.configs,
            Kind::Packages => &p.packages,
            Kind::Setup => &p.setup,
        }
    }

    fn list(self, p: &mut Profile) -> &mut Vec<String> {
        match self {
            Kind::Configs => &mut p.configs,
            Kind::Packages => &mut p.packages,
            Kind::Setup => &mut p.setup,
        }
    }
}

pub fn check_name(kind: Kind, name: &str) -> Result<()> {
    if !valid_name(name) {
        bail!(
            "invalid {} name `{name}` (use letters, digits, `-`, `_`)",
            kind.key()
        );
    }
    Ok(())
}

/// `dots.toml` text with `name` appended to `profile`'s `kind` list. Only
/// inserts text, so comments and layout stay; it only counts if the result
/// parses to exactly the old manifest plus `name`.
pub fn list_in_profile(src: &str, kind: Kind, name: &str, profile: &str) -> Result<String> {
    let m = Manifest::parse_for_repair(src)?;
    check_name(kind, name)?;
    let mut want = m.clone();
    let prof = want.profiles.get_mut(profile).with_context(|| {
        format!(
            "unknown profile `{profile}`; available: {}",
            m.profile_names()
        )
    })?;
    let key = kind.key();
    if kind.list(prof).iter().any(|x| x == name) {
        bail!("profile `{profile}` already lists `{name}` under `{key}`");
    }
    kind.list(prof).push(name.into());
    match append_to_profile(src, profile, key, name) {
        Some(out) if Manifest::parse_for_repair(&out).ok().as_ref() == Some(&want) => Ok(out),
        _ => bail!(
            "could not edit {MANIFEST} automatically; add \"{name}\" to `{key}` of [profiles.{profile}] by hand"
        ),
    }
}

/// `dots.toml` text with an empty `[packages.<name>]` at the end.
pub fn add_install(src: &str, name: &str) -> Result<String> {
    // A profile may already list `name`: the table is what is missing.
    let m = Manifest::parse_for_repair(src)?;
    check_name(Kind::Packages, name)?;
    if m.packages.contains_key(name) {
        bail!("[packages.{name}] already exists");
    }
    let out = insert_lines(src, src.len(), &format!("\n[packages.{name}]\n"));
    let mut want = m;
    want.packages.insert(name.into(), Packages::default());
    match Manifest::parse_for_repair(&out) {
        Ok(got) if got == want => Ok(out),
        _ => bail!("could not edit {MANIFEST} automatically; add [packages.{name}] by hand"),
    }
}

/// `["profiles", "mac"]` for a table header line like `[profiles.mac] # note`.
fn table_key(line: &str) -> Option<Vec<&str>> {
    let t = line.split('#').next()?.trim();
    let inner = t.strip_prefix('[')?.strip_suffix(']')?;
    Some(
        inner
            .split('.')
            .map(|k| k.trim().trim_matches('"'))
            .collect(),
    )
}

/// The last table whose header key matches `is`, as byte offsets: end of
/// its header line, end of its last entry (comments and blank lines after it
/// don't count), and where the next table starts.
struct Span {
    header_end: usize,
    last_entry_end: usize,
    end: usize,
}

fn last_table(src: &str, is: impl Fn(&[&str]) -> bool) -> Option<Span> {
    let mut span: Option<Span> = None;
    let mut inside = false;
    let mut at = 0;
    for line in src.split_inclusive('\n') {
        let t = line.trim();
        at += line.len();
        if let Some(key) = table_key(line) {
            inside = is(&key);
            if inside {
                span = Some(Span {
                    header_end: at,
                    last_entry_end: at,
                    end: at,
                });
            }
        } else if let Some(s) = span.as_mut().filter(|_| inside) {
            if !t.is_empty() && !t.starts_with('#') {
                s.last_entry_end = at;
            }
            s.end = at;
        }
    }
    span
}

/// `head` + `text` + `tail`, with `text` on lines of its own.
fn insert_lines(src: &str, at: usize, text: &str) -> String {
    let (head, tail) = src.split_at(at);
    let nl = if head.is_empty() || head.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{head}{nl}{text}{tail}")
}

/// `src` with `name` appended to the `key` list (`configs`, `packages`, `setup`) of
/// `[profiles.<p>]` (the key is added after its last entry if missing). `None`
/// if the profile is not a plain table.
fn append_to_profile(src: &str, p: &str, key_name: &str, name: &str) -> Option<String> {
    let span = last_table(src, |k| k == ["profiles", p])?;
    let mut key = None;
    let mut at = span.header_end;
    for line in src[span.header_end..span.end].split_inclusive('\n') {
        if line
            .trim_start()
            .strip_prefix(key_name)
            .is_some_and(|r| r.trim_start().starts_with('='))
        {
            key = Some(at);
            break;
        }
        at += line.len();
    }
    let item = format!("\"{name}\"");
    let Some(key) = key else {
        return Some(insert_lines(
            src,
            span.last_entry_end,
            &format!("{key_name} = [{item}]\n"),
        ));
    };
    let eq = key + src[key..].find('=')?;
    let open = src[eq + 1..].find(|c: char| c != ' ' && c != '\t')? + eq + 1;
    (src.as_bytes()[open] == b'[').then(|| add_to_list(src, open, &item))?
}

/// Inserts `item` into the TOML list of strings whose `[` is at `open`, in the
/// list's own style (inline or one entry per line, trailing comma or not).
/// Only inserts: existing text, comments included, stays untouched.
fn add_to_list(src: &str, open: usize, item: &str) -> Option<String> {
    let b = src.as_bytes();
    let (mut i, mut last_end, mut multiline) = (open + 1, None, false);
    let close = loop {
        match *b.get(i)? {
            b']' => break i,
            b'\n' => multiline = true,
            b'#' => i += src[i..].find('\n').unwrap_or(src.len() - i) - 1,
            q @ (b'"' | b'\'') => {
                i += 1;
                while *b.get(i)? != q {
                    i += if q == b'"' && b[i] == b'\\' { 2 } else { 1 };
                }
                last_end = Some(i + 1);
            }
            _ => {}
        }
        i += 1;
    };
    let mut out = src.to_string();
    let Some(end) = last_end else {
        out.insert_str(open + 1, item);
        return Some(out);
    };
    // The first character after the last entry: `,` means trailing-comma style.
    let comma = src[end..close]
        .find(|c: char| c != ' ' && c != '\t')
        .map_or(close, |n| end + n);
    let trailing = b[comma] == b',';
    if !multiline {
        let (at, text) = if trailing {
            (comma + 1, format!(" {item},"))
        } else {
            (end, format!(", {item}"))
        };
        out.insert_str(at, &text);
        return Some(out);
    }
    // A new line after the last entry's line (or before `]` if it closes there).
    let line = &src[src[..end].rfind('\n').map_or(0, |n| n + 1)..];
    let indent = &line[..line.len() - line.trim_start().len()];
    let at = src[end..]
        .find('\n')
        .map_or(close, |n| (end + n).min(close));
    out.insert_str(
        at,
        &format!("\n{indent}{item}{}", if trailing { "," } else { "" }),
    );
    if !trailing {
        out.insert(end, ',');
    }
    Some(out)
}

// ---------------------------------------------------------------- ignore (V8)

/// A relative path is ignored if a glob matches the whole path or any single
/// component. `*` never crosses `/`.
pub struct Ignore {
    set: GlobSet,
}

impl Ignore {
    pub fn new<S: AsRef<str>>(patterns: impl IntoIterator<Item = S>) -> Result<Ignore> {
        let mut b = GlobSetBuilder::new();
        for pat in patterns {
            let pat = pat.as_ref();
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

/// First line of generated manifests: editor completion and validation
/// (Taplo / Even Better TOML).
const SCHEMA_LINE: &str =
    "#:schema https://raw.githubusercontent.com/emsrdl/dots/main/schema.json\n";

pub fn greenfield_manifest() -> String {
    format!("{SCHEMA_LINE}\n[profiles.base]\nwhen = \"always\"\nconfigs = [\"base\"]\n")
}

/// Top-level dirs that hold repo tooling, not `$HOME` mirrors.
const NON_MODULE_DIRS: &[&str] = &["scripts", "assets", "docs", SETUP_DIR, CONFIGS_DIR];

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

fn subdirs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && valid_name(n))
        .collect();
    v.sort();
    v
}

/// Config folders of a repo without `dots.toml`.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub names: Vec<String>,
    /// Top-level folders left alone: they don't mirror `$HOME` (V23).
    pub skipped: Vec<String>,
    /// Already under `configs/`.
    pub under_configs: bool,
}

/// A folder mirrors `$HOME` if a dotfile or dot-folder sits at its top
/// (`.config`, `.zshrc`), like every stow package.
fn mirrors_home(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .any(|n| n.starts_with('.') && !BUILTIN_IGNORE.contains(&n.as_str()))
}

/// Folders under `configs/`, or else the top-level folders that mirror
/// `$HOME` (stow layout); other top-level folders are reported, never moved.
pub fn find_configs(repo: &Path) -> Found {
    let under = repo.join(CONFIGS_DIR);
    if under.is_dir() {
        return Found {
            names: subdirs(&under),
            skipped: Vec::new(),
            under_configs: true,
        };
    }
    let (names, skipped) = subdirs(repo)
        .into_iter()
        .filter(|n| !NON_MODULE_DIRS.contains(&n.as_str()))
        .partition(|n| mirrors_home(&repo.join(n)));
    Found {
        names,
        skipped,
        under_configs: false,
    }
}

/// `dots.toml` text with one profile per config folder.
pub fn infer_manifest(names: &[String]) -> Result<String> {
    let mut out = SCHEMA_LINE.to_string();
    for n in names {
        out.push('\n');
        out.push_str(&format!("[profiles.{n}]\n"));
        if let Some(w) = infer_when(n) {
            out.push_str(&format!("when = {w}\n"));
        }
        out.push_str(&format!("configs = [\"{n}\"]\n"));
    }
    Manifest::parse(&out).context("inferred manifest is invalid")?;
    Ok(out)
}

pub fn starter_readme() -> String {
    "# dotfiles\n\n\
     Managed with [dots](https://github.com/emsrdl/dots).\n\n\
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
configs = ["base"]

[profiles.mac]
when = { os = "macos" }
configs = ["mac"]
packages = ["mac"]
setup = ["mac"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
configs = ["linux", "linux-arch"]
packages = ["linux-arch"]
setup = ["linux"]

[profiles.full]
configs = ["extended"]

[profiles.desktop]
packages = ["hyprland"]
setup = ["linux", "hyprland"]

[packages.mac]
brew = ["git", "cask:ghostty"]

[packages.linux-arch]
pacman = ["git"]
mise = ["carapace"]

[packages.hyprland]
pacman = ["ghostty"]
"#;

    fn names(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }

    #[test]
    fn v22_lint_finds_unused_and_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        for d in ["base", "parked"] {
            std::fs::create_dir_all(r.join(CONFIGS_DIR).join(d)).unwrap();
        }
        std::fs::create_dir_all(r.join(SETUP_DIR)).unwrap();
        std::fs::write(r.join(SETUP_DIR).join("bsae.sh"), "").unwrap();
        std::fs::write(r.join(SETUP_DIR).join("base.sh"), "").unwrap();
        let m = Manifest::parse(
            "[profiles.p]\nconfigs = [\"base\", \"gone\"]\npackages = [\"x\"]\nsetup = [\"base\"]\n\n[packages.x]\n[packages.idle]\n",
        )
        .unwrap();
        let w = m.lint(r, None).join("\n");
        for needle in [
            "configs/parked/ is in no profile",
            "[packages.idle] is in no profile",
            "configs `gone` has no folder",
            "setup/bsae.sh is in no profile",
        ] {
            assert!(w.contains(needle), "{needle}:\n{w}");
        }
        assert!(
            !w.contains("`base`") && !w.contains("[packages.x]") && !w.contains("base.sh"),
            "{w}"
        );
        // a machine whose profiles do not list `gone` is not told about its folder
        let m2 = Manifest::parse(
            "[profiles.p]\nconfigs = [\"base\"]\n\n[profiles.mac]\nconfigs = [\"gone\"]\n",
        )
        .unwrap();
        let mine = ["p".to_string()];
        assert!(
            !m2.lint(r, Some(&mine))
                .join("\n")
                .contains("`gone` has no folder")
        );
        assert!(m2.lint(r, None).join("\n").contains("`gone` has no folder"));
        assert_eq!(When::Always.describe(), "always");
        let when = When::If {
            os: vec![Os::Linux],
            has_cmd: vec!["pacman".into()],
        };
        assert_eq!(when.describe(), "linux + pacman");
    }

    #[test]
    fn parses_real_shape() {
        let m = Manifest::parse(REAL).unwrap();
        assert_eq!(m.profiles.len(), 5);
        assert_eq!(m.profiles["base"].when, Some(When::Always));
        assert_eq!(m.profiles["full"].when, None);
        assert_eq!(m.packages["mac"].brew, vec!["git", "cask:ghostty"]);
        assert_eq!(m.profiles["desktop"].setup, vec!["linux", "hyprland"]);
        assert_eq!(m.packages["hyprland"].pacman, vec!["ghostty"]);
        assert_eq!(
            m.all_configs().into_iter().collect::<Vec<_>>(),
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
            names(&s.configs),
            vec!["linux", "linux-arch", "base", "extended"]
        );
        assert_eq!(names(&s.packages), vec!["linux-arch", "hyprland"]);
        assert_eq!(names(&s.setup), vec!["linux", "hyprland"]);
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
            "[profiles.x]\npackages = [\"nope\"]",
            "[profiles.x]\nconfigs = [\"../up\"]",
            "[profiles.x]\nsetup = [\"../up\"]",
            "[packages.a]\ncask = [\"x\"]",
            "[packages.a]\nbrew = [\"cask:\"]",
            "ignore = [\"[\"]",
        ] {
            assert!(Manifest::parse(bad).is_err(), "accepted: {bad}");
        }
        // one name for configs, packages and a setup script
        let m = Manifest::parse(
            "[profiles.mac]\nconfigs = [\"mac\"]\npackages = [\"mac\"]\nsetup = [\"mac\"]\n[packages.mac]\n",
        )
        .unwrap();
        assert_eq!(m.profiles["mac"].setup, vec!["mac"]);
    }

    #[test]
    fn v22_setup_scripts_missing_or_misnamed_are_warnings() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::write(
            r.join(MANIFEST),
            "[profiles.p]\nconfigs = [\"i\"]\npackages = [\"i\"]\nsetup = [\"i\"]\n[packages.i]\n\n[profiles.q]\nsetup = [\"other\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(r.join("configs/i")).unwrap();
        std::fs::create_dir_all(r.join(SETUP_DIR)).unwrap();
        std::fs::write(r.join(SETUP_DIR).join("my.script.sh"), "").unwrap();
        // a missing script never blocks loading, on any machine
        let m = Manifest::load(r).unwrap();
        let all = m.lint(r, None).join("\n");
        assert!(all.contains("setup script `i` has no file"), "{all}");
        assert!(all.contains("setup script `other` has no file"), "{all}");
        assert!(all.contains("setup/my.script.sh can't be listed"), "{all}");
        // this machine only uses `p`: not told about `q`'s script
        let mine = m.lint(r, Some(&["p".to_string()])).join("\n");
        assert!(
            mine.contains("`i` has no file") && !mine.contains("`other`"),
            "{mine}"
        );
        std::fs::write(setup_path(r, "i"), "").unwrap();
        assert!(
            !m.lint(r, Some(&["p".to_string()]))
                .join("\n")
                .contains("no file")
        );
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
    fn list_in_profile_keeps_comments_and_validates() {
        let src = "# my dotfiles\n[profiles.mac]\nwhen = { os = \"macos\" }\nconfigs = [\"mac\"] # mine\n\n[packages.mac]\nbrew = [\"git\"]\n\n[packages.tools]\n";
        let out = list_in_profile(src, Kind::Configs, "work", "mac").unwrap();
        assert!(out.starts_with("# my dotfiles\n"), "{out}");
        assert!(
            out.contains("configs = [\"mac\", \"work\"] # mine"),
            "{out}"
        );
        let out = list_in_profile(&out, Kind::Setup, "mac", "mac").unwrap();
        assert!(out.contains("# mine\nsetup = [\"mac\"]\n"), "{out}");
        let out = list_in_profile(&out, Kind::Packages, "tools", "mac").unwrap();
        let m = Manifest::parse(&out).unwrap();
        assert_eq!(m.profiles["mac"].configs, vec!["mac", "work"]);
        assert_eq!(m.profiles["mac"].packages, vec!["tools"]);
        assert_eq!(m.profiles["mac"].setup, vec!["mac"]);

        for (kind, name, prof, needle) in [
            (
                Kind::Configs,
                "mac",
                "mac",
                "already lists `mac` under `configs`",
            ),
            (Kind::Setup, "x", "nope", "unknown profile `nope`"),
            (Kind::Configs, "a b", "mac", "invalid configs name"),
        ] {
            let e = list_in_profile(src, kind, name, prof)
                .unwrap_err()
                .to_string();
            assert!(e.contains(needle), "{name}: {e}");
        }
    }

    #[test]
    fn add_install_appends_a_table() {
        let src = "[profiles.mac]\nconfigs = [\"mac\"]\n";
        let out = add_install(src, "fonts").unwrap();
        assert_eq!(
            out,
            "[profiles.mac]\nconfigs = [\"mac\"]\n\n[packages.fonts]\n"
        );
        let e = add_install(&out, "fonts").unwrap_err().to_string();
        assert!(e.contains("already exists"), "{e}");
        assert!(add_install(src, "a b").is_err());
    }

    #[test]
    fn list_in_profile_edits_lists_in_their_own_style() {
        let add = |src: &str| list_in_profile(src, Kind::Configs, "x", "p");
        let cases = [
            ("[profiles.p]\nconfigs = []\n", "configs = [\"x\"]\n"),
            (
                "[profiles.p]\nconfigs=[\"a\"]\n",
                "configs=[\"a\", \"x\"]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\n  \"a\",\n  \"b\",\n]\n",
                "configs = [\n  \"a\",\n  \"b\",\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\n    \"a\"\n]\n",
                "configs = [\n    \"a\",\n    \"x\"\n]\n",
            ),
            (
                "[ profiles.\"p\" ] # work\nwhen = \"always\"\n",
                "[ profiles.\"p\" ] # work\nwhen = \"always\"\nconfigs = [\"x\"]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\"a\"]\n\n[profiles.q]\nconfigs = [\"b\"]\n",
                "[profiles.p]\nconfigs = [\"a\", \"x\"]\n\n[profiles.q]\nconfigs = [\"b\"]\n",
            ),
        ];
        for (src, want) in cases {
            let out = add(src).unwrap();
            assert!(out.ends_with(want) || out == want, "{src:?} ->\n{out}");
        }
        // comments are never touched; `]` inside a comment is not the end of the list
        for (src, want) in [
            (
                "[profiles.p]\nconfigs = [\n  \"a\" # keep\n]\n",
                "configs = [\n  \"a\", # keep\n  \"x\"\n]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\n  \"a\", # keep\n]\n",
                "configs = [\n  \"a\", # keep\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nconfigs = [ # see [docs]\n  \"a\",\n]\n",
                "configs = [ # see [docs]\n  \"a\",\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\n  \"a\",\n  \"b\",]\n",
                "configs = [\n  \"a\",\n  \"b\",\n  \"x\",]\n",
            ),
            (
                "[profiles.p]\nconfigs = [\"a\",]\n",
                "configs = [\"a\", \"x\",]\n",
            ),
        ] {
            let out = add(src).unwrap();
            assert!(out.ends_with(want), "{src:?} ->\n{out}");
        }

        // not a plain table: nothing written, a hint instead
        let e = add("profiles.p.configs = [\"a\"]\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("by hand"), "{e}");
    }

    #[test]
    fn templates_are_valid() {
        assert!(greenfield_manifest().starts_with(SCHEMA_LINE));
        let g = Manifest::parse(&greenfield_manifest()).unwrap();
        assert_eq!(g.profiles["base"].configs, vec!["base"]);
        assert!(starter_readme().contains("dots"));
    }

    #[test]
    fn infer_from_existing_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        for d in ["base", "mac", "linux-arch", "linux-debian", "extended"] {
            std::fs::create_dir_all(tmp.path().join(d).join(".config")).unwrap();
        }
        for d in ["scripts", "setup", ".git", "src"] {
            std::fs::create_dir(tmp.path().join(d)).unwrap();
        }
        std::fs::write(tmp.path().join("src/main.rs"), "").unwrap();
        std::fs::write(tmp.path().join("src/.DS_Store"), "").unwrap();
        let found = find_configs(tmp.path());
        assert!(!found.under_configs);
        assert_eq!(
            found.skipped,
            vec!["src"],
            "no dotfiles: not a $HOME mirror"
        );
        let n = found.names;
        assert_eq!(
            n,
            vec!["base", "extended", "linux-arch", "linux-debian", "mac"]
        );
        let src = infer_manifest(&n).unwrap();
        assert!(src.starts_with(SCHEMA_LINE));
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
        assert_eq!(m.profiles["mac"].configs, vec!["mac"]);

        std::fs::create_dir_all(tmp.path().join("configs/work")).unwrap();
        let found = find_configs(tmp.path());
        assert!(found.under_configs && found.names == ["work"] && found.skipped.is_empty());
    }

    #[test]
    fn v14_errors_name_the_problem_and_the_docs() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::write(r.join(MANIFEST), "[profile.mac]\nconfigs = [\"mac\"]\n").unwrap();
        let e = format!("{:#}", Manifest::load(r).unwrap_err());
        assert!(e.contains("profile") && e.contains(DOCS_URL), "{e}");
    }
}
