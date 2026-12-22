use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{ItemId, Result};

pub const PERSONAL_DIR: &str = "personal";
pub const IMPORTED_DIR: &str = "imported";
pub const ID_FILE: &str = ".sk1ll-id";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Personal,
    Imported,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: Option<ItemId>,
    pub name: String,
    pub origin: Origin,
    pub path: PathBuf,
    pub description: Option<String>,
    /// A personal skill with the same name as an import wins over it.
    pub shadows_import: bool,
}

/// All skills in the repo, by name. Personal skills take precedence.
pub fn discover(root: &Path) -> Result<Vec<Skill>> {
    let manifest = crate::item_id::manifest_on_disk(root)?;
    let ids = crate::item_id::claims_on_disk(root, &manifest, |_| true)?;
    crate::item_id::check_claims(&ids)?;
    discover_with(root, &ids)
}

pub(crate) fn discover_with(root: &Path, ids: &crate::item_id::Claims) -> Result<Vec<Skill>> {
    let mut skills = BTreeMap::new();
    for (relative, id) in ids {
        let origin = if relative.starts_with(IMPORTED_DIR) {
            Origin::Imported
        } else if relative.starts_with(PERSONAL_DIR) {
            Origin::Personal
        } else {
            continue;
        };
        let path = root.join(relative);
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let description = fs::read_to_string(&skill_md).ok().and_then(|t| frontmatter_field(&t, "description"));
        let shadows_import = origin == Origin::Personal && skills.contains_key(&name);
        skills.insert(name.clone(), Skill { id: id.clone(), name, origin, path, description, shadows_import });
    }
    Ok(skills.into_values().collect())
}

/// A top-level scalar of the YAML frontmatter, such as `description`. The
/// frontmatter may be cut off before its closing `---`. Harnesses accept some
/// that isn't valid YAML (an unquoted `description: Use this: always`), so
/// what doesn't parse is read line by line.
pub fn frontmatter_field(text: &str, key: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    if let Ok(mapping) = serde_yaml_ng::from_str::<serde_yaml_ng::Mapping>(&body.join("\n")) {
        use serde_yaml_ng::Value;
        let text = match mapping.get(key)? {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return None,
        };
        return Some(text).filter(|s| !s.is_empty());
    }
    let (i, rest) =
        body.iter().enumerate().find_map(|(i, l)| Some((i, l.strip_prefix(key)?.strip_prefix(':')?.trim())))?;
    if rest.starts_with('>') || rest.starts_with('|') {
        let block: Vec<&str> =
            body[i + 1..].iter().take_while(|l| l.starts_with([' ', '\t']) || l.is_empty()).map(|l| l.trim()).collect();
        let joined = block.join(if rest.starts_with('>') { " " } else { "\n" });
        return Some(joined.trim().to_string()).filter(|s| !s.is_empty());
    }
    let v = rest.trim_matches(|c| c == '"' || c == '\'');
    Some(v.to_string()).filter(|s| !s.is_empty())
}

/// Splits `---` frontmatter from the body. Returns `(None, text)` if absent.
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return (None, text);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim() == "---" {
            return (Some(&rest[..offset]), &rest[offset + line.len()..]);
        }
        offset += line.len();
    }
    (None, text)
}
