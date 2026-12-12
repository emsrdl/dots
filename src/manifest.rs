//! `dots.toml`: profiles select modules (config folders), installs (package
//! bundles) and setup scripts. Only profiles combine them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use toml::Value;

use crate::util::Os;

pub const MANIFEST: &str = "dots.toml";
pub const SETUP_DIR: &str = "setup";
pub const MODULES_DIR: &str = "modules";

/// Folder of module `name`: `<repo>/modules/<name>`.
pub fn module_dir(repo: &Path, name: &str) -> std::path::PathBuf {
    repo.join(MODULES_DIR).join(name)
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
    pub modules: Vec<String>,
    pub installs: Vec<String>,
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
    pub installs: BTreeMap<String, Packages>,
}

/// What a machine's profiles resolve to, in profile order, deduplicated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub modules: Vec<String>,
    pub installs: Vec<String>,
    pub setup: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    profiles: BTreeMap<String, RawProfile>,
    /// Old schema (packages per module); only read to explain the migration.
    modules: Option<toml::Table>,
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
        let raw: Raw = toml::from_str(src)?;
        if let Some(old) = raw.modules {
            let names: Vec<&str> = old.keys().map(String::as_str).collect();
            bail!(
                "[modules.*] tables are gone ({}): move their packages into [installs.<name>] \
                 and list that install in the profile; list setup scripts under the profile's `setup`",
                names.join(", ")
            );
        }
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
                    setup: p.setup,
                },
            );
        }
        let m = Manifest {
            ignore: raw.ignore,
            profiles,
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
        for n in self.profiles.keys().chain(self.installs.keys()) {
            if !valid_name(n) {
                bail!("invalid name `{n}` (use letters, digits, `-`, `_`)");
            }
        }
        for (name, p) in &self.profiles {
            for (kind, list) in [("module", &p.modules), ("setup script", &p.setup)] {
                if let Some(bad) = list.iter().find(|n| !valid_name(n)) {
                    bail!("profile `{name}`: invalid {kind} name `{bad}`");
                }
            }
            for i in &p.installs {
                if !self.installs.contains_key(i) {
                    bail!("profile `{name}`: install `{i}` has no [installs.{i}] section");
                }
            }
        }
        for (n, pk) in &self.installs {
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
        if !repo.join(MODULES_DIR).is_dir() {
            let at_root: Vec<&str> = self
                .all_modules()
                .into_iter()
                .filter(|m| repo.join(m).is_dir())
                .collect();
            if !at_root.is_empty() {
                bail!(
                    "module folders belong in `{MODULES_DIR}/`; move them with `git -C {} mv {} {MODULES_DIR}/` (after `mkdir {MODULES_DIR}`)",
                    repo.display(),
                    at_root.join(" ")
                );
            }
        }
        for (name, p) in &self.profiles {
            for s in &p.setup {
                if !setup_path(repo, s).is_file() {
                    bail!(
                        "profile `{name}`: setup script `{s}` has no {SETUP_DIR}/{s}.sh (create it with `dots add setup {s}`)"
                    );
                }
            }
        }
        Ok(())
    }

    /// Every module some profile lists.
    pub fn all_modules(&self) -> BTreeSet<&str> {
        self.profiles
            .values()
            .flat_map(|p| p.modules.iter())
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
                (&mut s.modules, &p.modules),
                (&mut s.installs, &p.installs),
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

    /// Repo warnings (V22): modules, installs and setup scripts no profile
    /// uses, profile modules without a folder. Errors are `load`'s job.
    /// `machine`: this machine's profiles; then only its modules are checked
    /// for a folder (`None`: every profile, for `check` and `init`).
    pub fn lint(&self, repo: &Path, machine: Option<&[String]>) -> Vec<String> {
        let in_profiles = |pick: fn(&Profile) -> &Vec<String>| -> BTreeSet<&str> {
            self.profiles
                .values()
                .flat_map(|p| pick(p).iter())
                .map(String::as_str)
                .collect()
        };
        let (used_modules, used_installs, used_setup) = (
            in_profiles(|p| &p.modules),
            in_profiles(|p| &p.installs),
            in_profiles(|p| &p.setup),
        );
        let folders = subdirs(&repo.join(MODULES_DIR));
        let mut w = Vec::new();
        for n in folders
            .iter()
            .filter(|n| !used_modules.contains(n.as_str()))
        {
            w.push(format!(
                "module `{n}` is in no profile, so it is never used (add it to a profile in {MANIFEST})"
            ));
        }
        for n in self
            .installs
            .keys()
            .filter(|n| !used_installs.contains(n.as_str()))
        {
            w.push(format!(
                "install `{n}` is in no profile, so it is never used (add it to a profile in {MANIFEST})"
            ));
        }
        let mine = machine.and_then(|p| self.select(p).ok());
        let wanted = used_modules.iter().filter(|n| {
            mine.as_ref()
                .is_none_or(|s| s.modules.iter().any(|m| m == *n))
        });
        for n in wanted {
            if !module_dir(repo, n).is_dir() {
                w.push(format!(
                    "module `{n}` has no folder: create `{MODULES_DIR}/{n}/` or run `dots add module {n}`"
                ));
            }
        }
        for n in setup_scripts(repo)
            .iter()
            .filter(|n| !used_setup.contains(n.as_str()))
        {
            w.push(format!(
                "{SETUP_DIR}/{n}.sh is in no profile, so it never runs (add it to a profile's `setup` in {MANIFEST})"
            ));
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

/// `dots.toml` text with `module` appended to `profile`'s modules, or to a new
/// profile named after the module. Only inserts text, so comments and layout stay;
/// it only counts if the result parses to exactly the old manifest plus `module`.
pub fn add_module_to(src: &str, module: &str, profile: Option<&str>) -> Result<String> {
    let m = Manifest::parse(src)?;
    if !valid_name(module) {
        bail!("invalid module name `{module}` (use letters, digits, `-`, `_`)");
    }
    let mut want = m.clone();
    let (out, p) = match profile {
        Some(p) => {
            let prof = want.profiles.get_mut(p).with_context(|| {
                format!("unknown profile `{p}`; available: {}", m.profile_names())
            })?;
            if prof.modules.iter().any(|x| x == module) {
                bail!("profile `{p}` already has module `{module}`");
            }
            prof.modules.push(module.into());
            (append_to_profile(src, p, "modules", module), p)
        }
        None => {
            if m.profiles.contains_key(module) {
                bail!("profile `{module}` already exists; use --profile {module}");
            }
            want.profiles.insert(
                module.into(),
                Profile {
                    modules: vec![module.into()],
                    ..Profile::default()
                },
            );
            let block = format!("[profiles.{module}]\nmodules = [\"{module}\"]\n");
            (Some(insert_profile(src, &block)), module)
        }
    };
    match out {
        Some(out) if Manifest::parse(&out).ok().as_ref() == Some(&want) => Ok(out),
        _ => bail!(
            "could not edit {MANIFEST} automatically; add \"{module}\" to the modules of [profiles.{p}] by hand"
        ),
    }
}

/// `dots.toml` text with setup script `name` appended to `profile`'s `setup`;
/// verified by re-parsing like [`add_module_to`].
pub fn add_setup_to(src: &str, name: &str, profile: &str) -> Result<String> {
    let m = Manifest::parse(src)?;
    if !valid_name(name) {
        bail!("invalid setup script name `{name}` (use letters, digits, `-`, `_`)");
    }
    let mut want = m.clone();
    let prof = want.profiles.get_mut(profile).with_context(|| {
        format!(
            "unknown profile `{profile}`; available: {}",
            m.profile_names()
        )
    })?;
    if prof.setup.iter().any(|x| x == name) {
        bail!("profile `{profile}` already runs setup `{name}`");
    }
    prof.setup.push(name.into());
    match append_to_profile(src, profile, "setup", name) {
        Some(out) if Manifest::parse(&out).ok().as_ref() == Some(&want) => Ok(out),
        _ => bail!(
            "could not edit {MANIFEST} automatically; add \"{name}\" to the setup of [profiles.{profile}] by hand"
        ),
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

/// `src` with a new profile `block` right after the last profile's last
/// entry (where the other profiles are), or at the end.
fn insert_profile(src: &str, block: &str) -> String {
    match last_table(src, |k| k.first() == Some(&"profiles")) {
        Some(last) => insert_lines(src, last.last_entry_end, &format!("\n{block}")),
        None if src.trim().is_empty() => block.to_string(),
        None => insert_lines(src, src.len(), &format!("\n{block}")),
    }
}

/// `src` with `name` appended to the `key` list (`modules`, `setup`) of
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
    format!("{SCHEMA_LINE}\n[profiles.base]\nwhen = \"always\"\nmodules = [\"base\"]\n")
}

/// Top-level dirs that hold repo tooling, not `$HOME` mirrors.
const NON_MODULE_DIRS: &[&str] = &["scripts", "assets", "docs", SETUP_DIR, MODULES_DIR];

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

/// Module folders of a repo without `dots.toml`.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub names: Vec<String>,
    /// Top-level folders left alone: they don't mirror `$HOME` (V23).
    pub skipped: Vec<String>,
    /// Already under `modules/`.
    pub under_modules: bool,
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

/// Folders under `modules/`, or else the top-level folders that mirror
/// `$HOME` (stow layout); other top-level folders are reported, never moved.
pub fn find_modules(repo: &Path) -> Found {
    let under = repo.join(MODULES_DIR);
    if under.is_dir() {
        return Found {
            names: subdirs(&under),
            skipped: Vec::new(),
            under_modules: true,
        };
    }
    let (names, skipped) = subdirs(repo)
        .into_iter()
        .filter(|n| !NON_MODULE_DIRS.contains(&n.as_str()))
        .partition(|n| mirrors_home(&repo.join(n)));
    Found {
        names,
        skipped,
        under_modules: false,
    }
}

/// `dots.toml` text with one profile per module.
pub fn infer_manifest(names: &[String]) -> Result<String> {
    let mut out = SCHEMA_LINE.to_string();
    for n in names {
        out.push('\n');
        out.push_str(&format!("[profiles.{n}]\n"));
        if let Some(w) = infer_when(n) {
            out.push_str(&format!("when = {w}\n"));
        }
        out.push_str(&format!("modules = [\"{n}\"]\n"));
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
modules = ["base"]

[profiles.mac]
when = { os = "macos" }
modules = ["mac"]
installs = ["mac"]
setup = ["mac"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
modules = ["linux", "linux-arch"]
installs = ["linux-arch"]
setup = ["linux"]

[profiles.full]
modules = ["extended"]

[profiles.desktop]
installs = ["hyprland"]
setup = ["linux", "hyprland"]

[installs.mac]
brew = ["git", "cask:ghostty"]

[installs.linux-arch]
pacman = ["git"]
mise = ["carapace"]

[installs.hyprland]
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
            std::fs::create_dir_all(r.join(MODULES_DIR).join(d)).unwrap();
        }
        std::fs::create_dir_all(r.join(SETUP_DIR)).unwrap();
        std::fs::write(r.join(SETUP_DIR).join("bsae.sh"), "").unwrap();
        std::fs::write(r.join(SETUP_DIR).join("base.sh"), "").unwrap();
        let m = Manifest::parse(
            "[profiles.p]\nmodules = [\"base\", \"gone\"]\ninstalls = [\"x\"]\nsetup = [\"base\"]\n\n[installs.x]\n[installs.idle]\n",
        )
        .unwrap();
        let w = m.lint(r, None).join("\n");
        for needle in [
            "module `parked` is in no profile",
            "install `idle` is in no profile",
            "module `gone` has no folder",
            "setup/bsae.sh is in no profile",
        ] {
            assert!(w.contains(needle), "{needle}:\n{w}");
        }
        assert!(
            !w.contains("`base`") && !w.contains("install `x`") && !w.contains("base.sh"),
            "{w}"
        );
        // a machine whose profiles do not list `gone` is not told about its folder
        let m2 = Manifest::parse(
            "[profiles.p]\nmodules = [\"base\"]\n\n[profiles.mac]\nmodules = [\"gone\"]\n",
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
        assert_eq!(m.installs["mac"].brew, vec!["git", "cask:ghostty"]);
        assert_eq!(m.profiles["desktop"].setup, vec!["linux", "hyprland"]);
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
        assert_eq!(names(&s.installs), vec!["linux-arch", "hyprland"]);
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
            "[profiles.x]\ninstalls = [\"nope\"]",
            "[profiles.x]\nmodules = [\"../up\"]",
            "[profiles.x]\nsetup = [\"../up\"]",
            "[installs.a]\ncask = [\"x\"]",
            "[installs.a]\nbrew = [\"cask:\"]",
            "ignore = [\"[\"]",
        ] {
            assert!(Manifest::parse(bad).is_err(), "accepted: {bad}");
        }
        // old schema: packages per module → explained, not a generic error
        let e = Manifest::parse("[modules.mac]\nbrew = [\"git\"]")
            .unwrap_err()
            .to_string();
        assert!(e.contains("[modules.*] tables are gone (mac)"), "{e}");
        // one name for a module, an install and a setup script
        let m = Manifest::parse(
            "[profiles.mac]\nmodules = [\"mac\"]\ninstalls = [\"mac\"]\nsetup = [\"mac\"]\n[installs.mac]\n",
        )
        .unwrap();
        assert_eq!(m.profiles["mac"].setup, vec!["mac"]);
    }

    #[test]
    fn v14_validates_against_repo_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::write(
            r.join(MANIFEST),
            "[profiles.p]\nmodules = [\"i\"]\ninstalls = [\"i\"]\nsetup = [\"i\"]\n[installs.i]\n",
        )
        .unwrap();
        let e = format!("{:#}", Manifest::load(r).unwrap_err());
        assert!(e.contains("setup script `i` has no setup/i.sh"), "{e}");
        std::fs::create_dir_all(r.join("modules/i")).unwrap();
        std::fs::create_dir_all(r.join(SETUP_DIR)).unwrap();
        std::fs::write(setup_path(r, "i"), "").unwrap();
        Manifest::load(r).unwrap();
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
        let src = "# my dotfiles\n[profiles.mac]\nwhen = { os = \"macos\" }\nmodules = [\"mac\"] # mine\n\n[installs.mac]\nbrew = [\"git\"]\n\n[installs.tools]\n";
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
            ("a b", None, "invalid module name"),
        ] {
            let e = add_module_to(src, name, prof).unwrap_err().to_string();
            assert!(e.contains(needle), "{name}: {e}");
        }
    }

    #[test]
    fn add_setup_appends_to_profile() {
        let src = "[profiles.mac]\nmodules = [\"mac\"] # mine\n\n[installs.tools]\n";
        let out = add_setup_to(src, "mac", "mac").unwrap();
        assert!(
            out.contains("modules = [\"mac\"] # mine\nsetup = [\"mac\"]\n"),
            "{out}"
        );
        let out = add_setup_to(&out, "fonts", "mac").unwrap();
        assert_eq!(
            Manifest::parse(&out).unwrap().profiles["mac"].setup,
            vec!["mac", "fonts"]
        );
        for (name, prof, needle) in [
            ("fonts", "mac", "already runs setup `fonts`"),
            ("x", "nope", "unknown profile `nope`"),
            ("a b", "mac", "invalid setup script name"),
        ] {
            let e = add_setup_to(&out, name, prof).unwrap_err().to_string();
            assert!(e.contains(needle), "{name}: {e}");
        }
    }

    #[test]
    fn add_module_edits_lists_in_their_own_style() {
        let add = |src: &str| add_module_to(src, "x", Some("p"));
        let cases = [
            ("[profiles.p]\nmodules = []\n", "modules = [\"x\"]\n"),
            (
                "[profiles.p]\nmodules=[\"a\"]\n",
                "modules=[\"a\", \"x\"]\n",
            ),
            (
                "[profiles.p]\nmodules = [\n  \"a\",\n  \"b\",\n]\n",
                "modules = [\n  \"a\",\n  \"b\",\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nmodules = [\n    \"a\"\n]\n",
                "modules = [\n    \"a\",\n    \"x\"\n]\n",
            ),
            (
                "[ profiles.\"p\" ] # work\nwhen = \"always\"\n",
                "[ profiles.\"p\" ] # work\nwhen = \"always\"\nmodules = [\"x\"]\n",
            ),
            (
                "[profiles.p]\nmodules = [\"a\"]\n\n[profiles.q]\nmodules = [\"b\"]\n",
                "[profiles.p]\nmodules = [\"a\", \"x\"]\n\n[profiles.q]\nmodules = [\"b\"]\n",
            ),
        ];
        for (src, want) in cases {
            let out = add(src).unwrap();
            assert!(out.ends_with(want) || out == want, "{src:?} ->\n{out}");
        }
        // a comment after the last profile (e.g. a section divider) stays below the new profile
        let src = "[profiles.a]\nmodules = [\"a\"]\n\n# --- INSTALLS ---\n\n[installs.a]\n";
        let out = add_module_to(src, "w", None).unwrap();
        assert!(
            out.contains("[profiles.w]\nmodules = [\"w\"]\n\n# --- INSTALLS ---\n\n[installs.a]"),
            "{out}"
        );

        // a new profile goes after the existing ones, before other tables
        let src = "[profiles.a]\nmodules = [\"a\"]\n\n[installs.a]\nbrew = [\"git\"]\n";
        let out = add_module_to(src, "w", None).unwrap();
        assert_eq!(
            out,
            "[profiles.a]\nmodules = [\"a\"]\n\n[profiles.w]\nmodules = [\"w\"]\n\n[installs.a]\nbrew = [\"git\"]\n"
        );

        // comments are never touched; `]` inside a comment is not the end of the list
        for (src, want) in [
            (
                "[profiles.p]\nmodules = [\n  \"a\" # keep\n]\n",
                "modules = [\n  \"a\", # keep\n  \"x\"\n]\n",
            ),
            (
                "[profiles.p]\nmodules = [\n  \"a\", # keep\n]\n",
                "modules = [\n  \"a\", # keep\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nmodules = [ # see [docs]\n  \"a\",\n]\n",
                "modules = [ # see [docs]\n  \"a\",\n  \"x\",\n]\n",
            ),
            (
                "[profiles.p]\nmodules = [\n  \"a\",\n  \"b\",]\n",
                "modules = [\n  \"a\",\n  \"b\",\n  \"x\",]\n",
            ),
            (
                "[profiles.p]\nmodules = [\"a\",]\n",
                "modules = [\"a\", \"x\",]\n",
            ),
        ] {
            let out = add(src).unwrap();
            assert!(out.ends_with(want), "{src:?} ->\n{out}");
        }

        // not a plain table: nothing written, a hint instead
        let e = add("profiles.p.modules = [\"a\"]\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("by hand"), "{e}");
    }

    #[test]
    fn templates_are_valid() {
        assert!(greenfield_manifest().starts_with(SCHEMA_LINE));
        let g = Manifest::parse(&greenfield_manifest()).unwrap();
        assert_eq!(g.profiles["base"].modules, vec!["base"]);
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
        let found = find_modules(tmp.path());
        assert!(!found.under_modules);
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
        assert_eq!(m.profiles["mac"].modules, vec!["mac"]);

        std::fs::create_dir_all(tmp.path().join("modules/work")).unwrap();
        let found = find_modules(tmp.path());
        assert!(found.under_modules && found.names == ["work"] && found.skipped.is_empty());
    }

    #[test]
    fn v14_old_layout_gets_move_hint() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::write(r.join(MANIFEST), "[profiles.p]\nmodules = [\"base\"]\n").unwrap();
        std::fs::create_dir(r.join("base")).unwrap();
        let e = format!("{:#}", Manifest::load(r).unwrap_err());
        assert!(e.contains("mv base modules/"), "{e}");
        std::fs::create_dir_all(r.join("modules")).unwrap();
        Manifest::load(r).unwrap();
    }
}
