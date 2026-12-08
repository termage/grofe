//! `[resume]` and `[resume.trust.<name>]`: which programs may be resumed
//! after a restart (program-resume spec). Merged key by key across layers.

use std::collections::BTreeMap;

use toml::de::{DeTable, DeValue};

use super::{FileCtx, Loader, entries};

/// One `[resume.trust.<name>]` rule; a key no layer set is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigTrust {
    /// `argv[0]` names the rule matches; the rule's own name if unset.
    pub command: Option<Vec<String>>,
    /// Directories the cwd must be under; empty is anywhere.
    pub dir: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

/// The merged `[resume]` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigResume {
    /// The built-in claude, codex and opencode rules.
    pub defaults: bool,
    /// Accept OSC 7577 reports in a server running as root.
    pub allow_root: bool,
    pub trust: BTreeMap<String, ConfigTrust>,
}

impl Default for ConfigResume {
    fn default() -> Self {
        ConfigResume {
            defaults: true,
            allow_root: false,
            trust: BTreeMap::new(),
        }
    }
}

const KEYS: [&str; 3] = ["defaults", "allow-root", "trust"];
const TRUST_KEYS: [&str; 3] = ["command", "dir", "enabled"];

impl Loader {
    /// `[resume]`.
    pub(super) fn resume(&mut self, f: &FileCtx, line: usize, v: &DeValue) {
        let DeValue::Table(t) = v else {
            let msg = format!("expected a table, found {}", v.type_str());
            return self.error(f.path, line, "resume", msg);
        };
        for (k, v) in entries(t) {
            let field = k.get_ref().as_ref();
            let at = f.line(k.span().start);
            let key = format!("resume.{field}");
            let result = match (field, v.get_ref()) {
                ("defaults", DeValue::Boolean(b)) => {
                    self.resume.defaults = *b;
                    Ok(())
                }
                ("allow-root", DeValue::Boolean(b)) => {
                    self.resume.allow_root = *b;
                    Ok(())
                }
                ("defaults" | "allow-root", _) => Err("expected a boolean".to_string()),
                ("trust", DeValue::Table(rules)) => {
                    self.trust(f, rules);
                    continue;
                }
                ("trust", _) => Err("expected a table of rules".to_string()),
                (other, _) => {
                    self.unknown_key(f, at, &key, other, &KEYS);
                    continue;
                }
            };
            match result {
                Ok(()) => self.provenance.set(&key, f.source(at)),
                Err(msg) => self.error(f.path, at, &key, msg),
            }
        }
    }

    fn trust(&mut self, f: &FileCtx, t: &DeTable) {
        for (k, v) in entries(t) {
            let name = k.get_ref().to_string();
            let key = format!("resume.trust.{name}");
            let line = f.line(k.span().start);
            let DeValue::Table(fields) = v.get_ref() else {
                let msg = format!("expected a table, found {}", v.get_ref().type_str());
                self.error(f.path, line, &key, msg);
                continue;
            };
            let mut seen = ConfigTrust::default();
            for (fk, fv) in entries(fields) {
                let field = fk.get_ref().as_ref();
                let at = f.line(fk.span().start);
                let fkey = format!("{key}.{field}");
                let result = match (field, fv.get_ref()) {
                    ("command", v) => strings(v).map(|w| seen.command = Some(w)),
                    ("dir", v) => strings(v).map(|w| seen.dir = Some(w)),
                    ("enabled", DeValue::Boolean(b)) => {
                        seen.enabled = Some(*b);
                        Ok(())
                    }
                    ("enabled", _) => Err("expected a boolean".to_string()),
                    (other, _) => {
                        self.unknown_key(f, at, &fkey, other, &TRUST_KEYS);
                        continue;
                    }
                };
                match result {
                    Ok(()) => self.provenance.set(&fkey, f.source(at)),
                    Err(msg) => self.error(f.path, at, &fkey, msg),
                }
            }
            let merged = self.resume.trust.entry(name).or_default();
            merged.command = seen.command.or(merged.command.take());
            merged.dir = seen.dir.or(merged.dir.take());
            merged.enabled = seen.enabled.or(merged.enabled);
        }
    }
}

/// A non-empty string, or an array of them (`dir = "~/code"` is one).
fn strings(v: &DeValue) -> Result<Vec<String>, String> {
    let list = match v {
        DeValue::String(s) => vec![s.to_string()],
        DeValue::Array(a) => super::agents::words(a)?,
        other => {
            return Err(format!(
                "expected a string or an array of strings, found {}",
                other.type_str()
            ));
        }
    };
    if list.is_empty() || list.iter().any(String::is_empty) {
        return Err("expected at least one non-empty string".to_string());
    }
    Ok(list)
}
